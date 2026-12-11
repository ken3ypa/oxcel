# frozen_string_literal: true

require "rexml/document"
require "zlib"
require "uri"
require "tempfile"
require "tmpdir"
require "open3"

module OoxmlOracle
  WORKSHEET_ELEMENT_ORDER = %w[
    sheetPr
    dimension
    sheetViews
    sheetFormatPr
    cols
    sheetData
    sheetCalcPr
    sheetProtection
    protectedRanges
    scenarios
    autoFilter
    sortState
    dataConsolidate
    customSheetViews
    mergeCells
    phoneticPr
    conditionalFormatting
    dataValidations
    hyperlinks
    printOptions
    pageMargins
    pageSetup
    headerFooter
    rowBreaks
    colBreaks
    customProperties
    cellWatches
    ignoredErrors
    smartTags
    drawing
    drawingHF
    legacyDrawing
    legacyDrawingHF
    picture
    oleObjects
    controls
    webPublishItems
    tableParts
    extLst
  ].freeze

  WORKBOOK_ELEMENT_ORDER = %w[
    fileVersion
    fileSharing
    workbookPr
    workbookProtection
    bookViews
    sheets
    functionGroups
    externalReferences
    definedNames
    calcPr
    oleSize
    customWorkbookViews
    pivotCaches
    smartTagPr
    smartTagTypes
    webPublishing
    fileRecoveryPr
    webPublishObjects
    extLst
  ].freeze

  TABLE_ELEMENT_ORDER = %w[
    autoFilter
    sortState
    tableColumns
    tableStyleInfo
    extLst
  ].freeze

  WORKSHEET_CONTENT_TYPE = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
  WORKBOOK_CONTENT_TYPE = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"
  WORKBOOK_MACRO_CONTENT_TYPE = "application/vnd.ms-excel.sheet.macroEnabled.main+xml"

  module_function

  def validate(bytes)
    errors = []
    entries = extract_zip_entries(bytes, errors)
    return errors unless errors.empty?

    validate_xml_well_formedness(entries, errors)
    return errors unless errors.empty?

    lower_map = {}
    entries.each_key do |name|
      lower = name.downcase
      if lower_map.key?(lower)
        errors << "Duplicate ZIP entry (case-insensitive): #{name} and #{lower_map[lower]}"
      else
        lower_map[lower] = name
      end
    end

    parsed_xmls = {}
    entries.each do |name, data|
      next unless name.downcase.end_with?(".xml", ".rels")

      parsed_xmls[name] = REXML::Document.new(data)
    end

    ct_key = lower_map["[content_types].xml"]
    if ct_key.nil?
      errors << "Missing [Content_Types].xml"
      return errors
    end

    ct_doc = parsed_xmls[ct_key]
    overrides, _defaults = validate_content_types(ct_doc, entries, lower_map, errors)
    validate_relationships(entries, lower_map, parsed_xmls, errors)

    workbook_keys = find_parts_by_content_type(
      entries,
      overrides,
      [WORKBOOK_CONTENT_TYPE, WORKBOOK_MACRO_CONTENT_TYPE]
    )
    workbook_keys.each do |wb_key|
      doc = parsed_xmls[wb_key]
      validate_element_order(doc.root, WORKBOOK_ELEMENT_ORDER, wb_key, errors) if doc&.root
    end

    worksheet_keys = find_parts_by_content_type(entries, overrides, [WORKSHEET_CONTENT_TYPE])
    worksheet_keys.each do |ws_key|
      doc = parsed_xmls[ws_key]
      next unless doc&.root

      validate_worksheet(ws_key, doc, entries, lower_map, parsed_xmls, errors)
    end

    if ENV["OXCEL_OOXML_XSD_DIR"] && !ENV["OXCEL_OOXML_XSD_DIR"].empty?
      validate_with_xsd(entries, worksheet_keys, workbook_keys, ENV["OXCEL_OOXML_XSD_DIR"], errors)
    end

    errors
  end

  def extract_zip_entries(bytes, errors)
    raw = bytes.b
    unless raw.start_with?("PK\x03\x04".b) || raw.start_with?("PK\x05\x06".b)
      errors << "Not a valid ZIP archive (missing PK signature)"
      return {}
    end

    eocd_pos = find_eocd(raw)
    if eocd_pos.nil?
      errors << "ZIP archive missing End of Central Directory record"
      return {}
    end

    total_entries = raw.byteslice(eocd_pos + 10, 2).unpack1("v")
    cd_size = raw.byteslice(eocd_pos + 12, 4).unpack1("V")
    cd_offset = raw.byteslice(eocd_pos + 16, 4).unpack1("V")

    if total_entries == 0xFFFF || cd_size == 0xFFFFFFFF || cd_offset == 0xFFFFFFFF
      return extract_zip_entries_via_unzip(raw, errors)
    end

    entries = {}
    pos = cd_offset
    cd_end = cd_offset + cd_size
    while pos < cd_end
      if pos + 46 > raw.bytesize || raw.byteslice(pos, 4) != "PK\x01\x02".b
        errors << "Corrupt ZIP central directory header at offset #{pos}"
        return {}
      end

      compression = raw.byteslice(pos + 10, 2).unpack1("v")
      comp_size = raw.byteslice(pos + 20, 4).unpack1("V")
      name_len = raw.byteslice(pos + 28, 2).unpack1("v")
      extra_len = raw.byteslice(pos + 30, 2).unpack1("v")
      comment_len = raw.byteslice(pos + 32, 2).unpack1("v")
      local_offset = raw.byteslice(pos + 42, 4).unpack1("V")

      if comp_size == 0xFFFFFFFF || local_offset == 0xFFFFFFFF
        return extract_zip_entries_via_unzip(raw, errors)
      end

      name = raw.byteslice(pos + 46, name_len).force_encoding(Encoding::UTF_8)
      pos += 46 + name_len + extra_len + comment_len

      next if name.end_with?("/")

      if local_offset + 30 > raw.bytesize || raw.byteslice(local_offset, 4) != "PK\x03\x04".b
        errors << "Corrupt ZIP local file header for #{name}"
        return {}
      end

      local_name_len = raw.byteslice(local_offset + 26, 2).unpack1("v")
      local_extra_len = raw.byteslice(local_offset + 28, 2).unpack1("v")
      data_start = local_offset + 30 + local_name_len + local_extra_len
      comp_data = raw.byteslice(data_start, comp_size)

      data =
        case compression
        when 0
          comp_data
        when 8
          inflate_raw(comp_data)
        else
          errors << "Unsupported ZIP compression method #{compression} for #{name}"
          return {}
        end

      if entries.key?(name)
        errors << "Duplicate exact ZIP entry: #{name}"
        return {}
      end
      entries[name] = data
    end

    entries
  rescue Zlib::Error => e
    errors << "ZIP decompression failed: #{e.message}"
    {}
  end

  def find_eocd(raw)
    min_pos = [0, raw.bytesize - 65_557].max
    idx = raw.rindex("PK\x05\x06".b)
    while idx && idx >= min_pos
      comment_len = raw.byteslice(idx + 20, 2)&.unpack1("v")
      return idx if comment_len && idx + 22 + comment_len == raw.bytesize

      idx = raw.rindex("PK\x05\x06".b, idx - 1)
    end
    nil
  end

  def inflate_raw(comp_data)
    inflater = Zlib::Inflate.new(-Zlib::MAX_WBITS)
    begin
      inflater.inflate(comp_data) + inflater.finish
    ensure
      inflater.close
    end
  end

  def extract_zip_entries_via_unzip(raw, errors)
    entries = {}
    Tempfile.create(["ooxml_oracle", ".xlsx"]) do |tmp|
      tmp.binmode
      tmp.write(raw)
      tmp.flush
      Dir.mktmpdir do |dir|
        _out, err, status = Open3.capture3("unzip", "-qq", tmp.path, "-d", dir)
        unless status.success?
          errors << "unzip failed: #{err}"
          return {}
        end
        Dir.glob(File.join(dir, "**", "*"), File::FNM_DOTMATCH).each do |path|
          next if File.directory?(path)

          rel = path.delete_prefix("#{dir}/")
          entries[rel] = File.binread(path)
        end
      end
    end
    entries
  end

  def validate_xml_well_formedness(entries, errors)
    entries.each do |name, data|
      next unless name.downcase.end_with?(".xml", ".rels")

      begin
        REXML::Document.new(data)
      rescue REXML::ParseException => e
        errors << "Malformed XML in #{name}: #{e.message.lines.first&.strip}"
      end
    end
  end

  def validate_content_types(ct_doc, entries, lower_map, errors)
    defaults = {}
    overrides = {}

    ct_doc.root.each_element do |el|
      case el.name
      when "Default"
        ext = el.attributes["Extension"]&.downcase
        ctype = el.attributes["ContentType"]
        if ext.nil? || ext.empty? || ctype.nil? || ctype.empty?
          errors << "[Content_Types].xml has Default with missing Extension or ContentType"
        else
          defaults[ext] = ctype
        end
      when "Override"
        part = el.attributes["PartName"]
        ctype = el.attributes["ContentType"]
        if part.nil? || part.empty? || ctype.nil? || ctype.empty?
          errors << "[Content_Types].xml has Override with missing PartName or ContentType"
        else
          normalized = normalize_opc_path(part)
          overrides[normalized.downcase] = ctype
          unless lower_map.key?(normalized.downcase)
            errors << "[Content_Types].xml Override points to missing part: #{part}"
          end
        end
      end
    end

    entries.each_key do |name|
      lower = name.downcase
      next if lower == "[content_types].xml"

      next if overrides.key?(lower)

      base = File.basename(lower)
      ext = base.include?(".") ? base.split(".").last : ""
      unless defaults.key?(ext)
        errors << "Part #{name} is not covered by [Content_Types].xml (no Override and no Default for .#{ext})"
      end
    end

    [overrides, defaults]
  end

  def validate_relationships(entries, lower_map, parsed_xmls, errors)
    entries.each_key do |name|
      next unless name.downcase.end_with?(".rels")

      doc = parsed_xmls[name]
      next unless doc&.root

      base_dir = rels_base_dir(name)
      seen_ids = {}

      doc.root.each_element do |el|
        next unless el.name == "Relationship"

        id = el.attributes["Id"]
        target = el.attributes["Target"]
        target_mode = el.attributes["TargetMode"]

        if id.nil? || id.empty?
          errors << "#{name}: Relationship missing Id"
        elsif seen_ids.key?(id)
          errors << "#{name}: Duplicate Relationship Id #{id}"
        else
          seen_ids[id] = true
        end

        if target.nil? || target.empty?
          errors << "#{name}: Relationship #{id} missing Target"
          next
        end

        next if target_mode&.casecmp?("External")

        resolved = resolve_opc_target(base_dir, target)
        unless lower_map.key?(resolved.downcase)
          errors << "#{name}: Relationship #{id} target '#{target}' resolves to missing part '#{resolved}'"
        end
      end
    end
  end

  def rels_base_dir(rels_path)
    dir = File.dirname(rels_path)
    return "" if dir == "." || dir.downcase == "_rels"

    if File.basename(dir).downcase == "_rels"
      parent = File.dirname(dir)
      parent == "." ? "" : parent
    else
      dir
    end
  end

  def resolve_opc_target(base_dir, target)
    path_part = target.split("#", 2).first
    decoded = URI.decode_uri_component(path_part)
    combined =
      if decoded.start_with?("/")
        decoded.delete_prefix("/")
      elsif base_dir.empty?
        decoded
      else
        "#{base_dir}/#{decoded}"
      end

    parts = []
    combined.tr("\\", "/").split("/").each do |seg|
      next if seg.empty? || seg == "."

      if seg == ".."
        parts.pop
      else
        parts << seg
      end
    end
    parts.join("/")
  end

  def normalize_opc_path(part_name)
    decoded = URI.decode_uri_component(part_name)
    decoded.delete_prefix("/").tr("\\", "/")
  end

  def find_parts_by_content_type(entries, overrides, content_types)
    entries.keys.select do |name|
      ctype = overrides[name.downcase]
      ctype && content_types.include?(ctype)
    end
  end

  def validate_element_order(root, allowed_order, part_name, errors)
    order_index = {}
    allowed_order.each_with_index { |name, idx| order_index[name] = idx }

    last_idx = -1
    last_name = nil
    root.each_element do |el|
      idx = order_index[el.name]
      next if idx.nil?

      if idx < last_idx
        errors << "#{part_name}: <#{el.name}> appears after <#{last_name}>, violating OOXML schema element order"
      else
        last_idx = idx
        last_name = el.name
      end
    end
  end

  def validate_worksheet(ws_key, doc, _entries, lower_map, parsed_xmls, errors)
    root = doc.root
    validate_element_order(root, WORKSHEET_ELEMENT_ORDER, ws_key, errors)

    bounds = validate_sheet_data(ws_key, root.elements["sheetData"], errors)
    validate_dimension(ws_key, root.elements["dimension"], bounds, errors)
    validate_merge_cells(ws_key, root.elements["mergeCells"], errors)

    table_parts = root.elements["tableParts"]
    validate_table_parts(ws_key, table_parts, lower_map, parsed_xmls, errors) if table_parts
  end

  def validate_sheet_data(ws_key, sheet_data, errors)
    return nil unless sheet_data

    min_row = nil
    max_row = nil
    min_col = nil
    max_col = nil
    prev_row = 0

    sheet_data.each_element("row") do |row_el|
      row_num = parse_ascending_row_num(ws_key, row_el.attributes["r"], prev_row, errors)
      next if row_num == :invalid

      prev_row = row_num if row_num
      prev_col = 0

      row_el.each_element("c") do |cell_el|
        cell_ref = cell_el.attributes["r"]
        next if cell_ref.nil? || cell_ref.empty?

        parsed = parse_cell_ref(cell_ref)
        if parsed.nil?
          errors << "#{ws_key}: Invalid cell reference r='#{cell_ref}'"
          next
        end
        c_row, c_col = parsed

        if row_num && c_row != row_num
          errors << "#{ws_key}: Cell #{cell_ref} row #{c_row} does not match parent <row r='#{row_num}'>"
        end
        if c_col <= prev_col
          errors << "#{ws_key}: Cell columns in row #{row_num || c_row} not strictly ascending (#{cell_ref})"
        end
        prev_col = c_col

        min_row = c_row if min_row.nil? || c_row < min_row
        max_row = c_row if max_row.nil? || c_row > max_row
        min_col = c_col if min_col.nil? || c_col < min_col
        max_col = c_col if max_col.nil? || c_col > max_col
      end
    end

    min_row ? [min_row, max_row, min_col, max_col] : nil
  end

  def parse_ascending_row_num(ws_key, row_attr, prev_row, errors)
    return nil if row_attr.nil? || row_attr.empty?

    unless row_attr.match?(/\A[1-9]\d*\z/)
      errors << "#{ws_key}: Invalid row number r='#{row_attr}'"
      return :invalid
    end
    row_num = row_attr.to_i
    if row_num <= prev_row
      errors << "#{ws_key}: Row numbers not strictly ascending (#{row_num} after #{prev_row})"
    end
    row_num
  end

  def validate_dimension(ws_key, dimension, bounds, errors)
    return unless dimension

    dim_ref = dimension.attributes["ref"]
    return if dim_ref.nil? || dim_ref.empty?

    dim_range = parse_range(dim_ref)
    if dim_range.nil?
      errors << "#{ws_key}: Invalid <dimension ref='#{dim_ref}'>"
    elsif bounds
      min_row, max_row, min_col, max_col = bounds
      d_r1, d_c1, d_r2, d_c2 = dim_range
      if d_r1 > min_row || d_r2 < max_row || d_c1 > min_col || d_c2 < max_col
        errors << "#{ws_key}: <dimension ref='#{dim_ref}'> does not cover all cells (rows #{min_row}..#{max_row}, cols #{min_col}..#{max_col})"
      end
    end
  end

  def validate_merge_cells(ws_key, merge_cells, errors)
    return unless merge_cells

    ranges = []
    merge_cells.each_element("mergeCell") do |mc|
      ref = mc.attributes["ref"]
      parsed = parse_range(ref)
      if parsed.nil?
        errors << "#{ws_key}: Invalid <mergeCell ref='#{ref}'>"
      else
        ranges << [ref, parsed]
      end
    end

    count_attr = merge_cells.attributes["count"]
    if count_attr && !count_attr.empty? && count_attr.to_i != ranges.size
      errors << "#{ws_key}: <mergeCells count='#{count_attr}'> does not match actual count #{ranges.size}"
    end

    ranges.each_with_index do |(ref_a, (r1a, c1a, r2a, c2a)), i|
      ((i + 1)...ranges.size).each do |j|
        ref_b, (r1b, c1b, r2b, c2b) = ranges[j]
        if r1a <= r2b && r2a >= r1b && c1a <= c2b && c2a >= c1b
          errors << "#{ws_key}: Overlapping mergeCells #{ref_a} and #{ref_b}"
        end
      end
    end
  end

  def validate_table_parts(ws_key, table_parts, lower_map, parsed_xmls, errors)
    ws_dir = File.dirname(ws_key)
    ws_base = File.basename(ws_key)
    rels_candidate = ws_dir == "." ? "_rels/#{ws_base}.rels" : "#{ws_dir}/_rels/#{ws_base}.rels"
    rels_key = lower_map[rels_candidate.downcase]
    rels_map = {}

    if rels_key && (rels_doc = parsed_xmls[rels_key])&.root
      base_dir = rels_base_dir(rels_key)
      rels_doc.root.each_element do |el|
        next unless el.name == "Relationship"

        rid = el.attributes["Id"]
        target = el.attributes["Target"]
        rels_map[rid] = resolve_opc_target(base_dir, target) if rid && target
      end
    end

    part_els = table_parts.elements.select { |el| el.name == "tablePart" }
    count_attr = table_parts.attributes["count"]
    if count_attr && !count_attr.empty? && count_attr.to_i != part_els.size
      errors << "#{ws_key}: <tableParts count='#{count_attr}'> does not match actual count #{part_els.size}"
    end

    part_els.each do |tp|
      rid = tp.attributes["r:id"] || tp.attributes["id"]
      if rid.nil? || !rels_map.key?(rid)
        errors << "#{ws_key}: <tablePart> references unknown relationship '#{rid}'"
        next
      end

      table_path = lower_map[rels_map[rid].downcase]
      if table_path.nil?
        errors << "#{ws_key}: <tablePart r:id='#{rid}'> points to missing table part '#{rels_map[rid]}'"
        next
      end

      table_doc = parsed_xmls[table_path]
      next unless table_doc&.root

      validate_element_order(table_doc.root, TABLE_ELEMENT_ORDER, table_path, errors)
      t_ref = table_doc.root.attributes["ref"]
      parsed_ref = parse_range(t_ref)
      if parsed_ref.nil?
        errors << "#{table_path}: Invalid <table ref='#{t_ref}'>"
        next
      end

      _r1, c1, _r2, c2 = parsed_ref
      expected_cols = c2 - c1 + 1
      table_cols = table_doc.root.elements.find { |el| el.name == "tableColumns" }
      if table_cols.nil?
        errors << "#{table_path}: Missing <tableColumns>"
        next
      end

      col_els = table_cols.elements.select { |el| el.name == "tableColumn" }
      tc_count = table_cols.attributes["count"]
      if tc_count && !tc_count.empty? && tc_count.to_i != col_els.size
        errors << "#{table_path}: <tableColumns count='#{tc_count}'> does not match actual count #{col_els.size}"
      end
      if col_els.size != expected_cols
        errors << "#{table_path}: <tableColumns> count (#{col_els.size}) does not match ref '#{t_ref}' width (#{expected_cols})"
      end
    end
  end

  def parse_cell_ref(ref)
    return nil if ref.nil?

    m = ref.match(/\A([A-Za-z]{1,3})([1-9]\d*)\z/)
    return nil unless m

    col = col_letters_to_int(m[1])
    row = m[2].to_i
    return nil if col > 16_384 || row > 1_048_576

    [row, col]
  end

  def parse_range(ref)
    return nil if ref.nil? || ref.empty?

    parts = ref.split(":")
    if parts.size == 1
      cell = parse_cell_ref(parts[0])
      return nil unless cell

      [cell[0], cell[1], cell[0], cell[1]]
    elsif parts.size == 2
      start_cell = parse_cell_ref(parts[0])
      end_cell = parse_cell_ref(parts[1])
      return nil unless start_cell && end_cell
      return nil if start_cell[0] > end_cell[0] || start_cell[1] > end_cell[1]

      [start_cell[0], start_cell[1], end_cell[0], end_cell[1]]
    else
      nil
    end
  end

  def col_letters_to_int(letters)
    letters.upcase.each_byte.reduce(0) { |acc, b| acc * 26 + (b - 64) }
  end

  def validate_with_xsd(entries, worksheet_keys, workbook_keys, xsd_dir, errors)
    sml_xsd = File.join(xsd_dir, "sml.xsd")
    return unless File.exist?(sml_xsd)

    (workbook_keys + worksheet_keys).each do |part_name|
      Tempfile.create(["ooxml_xsd", ".xml"]) do |tmp|
        tmp.binmode
        tmp.write(entries[part_name])
        tmp.flush
        _out, err, status = Open3.capture3("xmllint", "--noout", "--schema", sml_xsd, tmp.path)
        unless status.success?
          errors << "XSD validation failed for #{part_name}: #{err.lines.first(3).join(' ').strip}"
        end
      end
    end
  end

  module Assertions
    def assert_valid_xlsx(bytes_or_path, msg = nil)
      bytes =
        if bytes_or_path.is_a?(Pathname)
          bytes_or_path.binread
        elsif bytes_or_path.respond_to?(:read)
          bytes_or_path.rewind if bytes_or_path.respond_to?(:rewind)
          bytes_or_path.read
        elsif bytes_or_path.is_a?(String) && !bytes_or_path.b.start_with?("PK".b) && File.exist?(bytes_or_path)
          File.binread(bytes_or_path)
        else
          bytes_or_path
        end

      errors = OoxmlOracle.validate(bytes)
      prefix = msg ? "#{msg}: " : ""
      assert_empty errors, "#{prefix}Invalid OOXML package:\n  - #{errors.join("\n  - ")}"
    end
  end
end
