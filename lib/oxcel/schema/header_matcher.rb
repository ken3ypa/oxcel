# frozen_string_literal: true

module Oxcel
  module Schema
    module HeaderMatcher
      AUTO_HEADER_SCAN_LIMIT = 15

      module_function

      def locate(reader, target_sheet, config, columns, duplicate_headers: :last)
        line, col_map, raw_header = if config.header_row.is_a?(Integer)
                                      locate_fixed_row(reader, target_sheet, config, columns, duplicate_headers: duplicate_headers)
                                    else
                                      locate_auto_row(reader, target_sheet, config, columns, duplicate_headers: duplicate_headers)
                                    end
        validate_duplicate_headers!(raw_header, columns) if raw_header && duplicate_headers == :raise
        [line, col_map]
      end

      def match_row(raw_row, columns, duplicate_headers: :last)
        match_row_with_exact_count(raw_row, columns, duplicate_headers: duplicate_headers).first
      end

      def match_row_with_exact_count(raw_row, columns, duplicate_headers: :last)
        exact_cells = raw_row.map { |cell| normalize_exact(cell) }
        loose_cells = raw_row.map { |cell| normalize_loose(cell) }
        col_map = {}
        used_indices = {}

        assign_pass(columns, exact_cells, col_map, used_indices, duplicate_headers: duplicate_headers) do |col|
          [normalize_exact(col.header)].reject(&:empty?)
        end
        assign_pass(columns, exact_cells, col_map, used_indices, duplicate_headers: duplicate_headers) do |col|
          ([col.name.to_s] + col.aliases).map { |label| normalize_exact(label) }.reject(&:empty?).uniq
        end
        exact_count = col_map.size

        assign_pass(columns, loose_cells, col_map, used_indices, duplicate_headers: duplicate_headers) do |col|
          exact = normalize_exact(col.header)
          exact == normalize_loose(col.header) ? [exact].reject(&:empty?) : []
        end
        assign_pass(columns, loose_cells, col_map, used_indices, duplicate_headers: duplicate_headers) do |col|
          ([col.name.to_s] + col.aliases).filter_map do |label|
            exact = normalize_exact(label)
            exact == normalize_loose(label) && !exact.empty? ? exact : nil
          end.uniq
        end

        [col_map, exact_count]
      end
      private_class_method :match_row_with_exact_count

      def locate_fixed_row(reader, target_sheet, config, columns, duplicate_headers: :last)
        target_line = config.header_row
        line_num = 0
        reader.each_row(
          target_sheet,
          coerce_integers: true,
          skip_empty: false,
          expand_merged: config.expand_merged,
          preserve_leading_empty: true
        ) do |raw_row|
          line_num += 1
          next if line_num < target_line

          return [target_line, match_row(raw_row, columns, duplicate_headers: duplicate_headers), raw_row]
        end
        [nil, {}, nil]
      end
      private_class_method :locate_fixed_row

      def locate_auto_row(reader, target_sheet, config, columns, duplicate_headers: :last)
        best_line = nil
        best_map = {}
        best_raw = nil
        best_score = [-1, -1, 0]
        required_total = columns.count(&:required)
        line_num = 0
        reader.each_row(
          target_sheet,
          coerce_integers: true,
          skip_empty: false,
          expand_merged: config.expand_merged,
          preserve_leading_empty: true
        ) do |raw_row|
          line_num += 1
          break if line_num > AUTO_HEADER_SCAN_LIMIT

          matched, exact_count = match_row_with_exact_count(raw_row, columns, duplicate_headers: duplicate_headers)
          next if matched.empty?

          required_count = columns.count { |col| col.required && matched.key?(col.name) }
          score = [required_count, exact_count, matched.size]
          if (score <=> best_score) > 0
            best_line = line_num
            best_map = matched
            best_raw = raw_row
            best_score = score
            break if required_count == required_total && exact_count == columns.size && matched.size == columns.size
          end
        end
        [best_line, best_map, best_raw]
      end
      private_class_method :locate_auto_row

      def validate_duplicate_headers!(raw_row, columns)
        exact_cells = raw_row.map { |cell| normalize_exact(cell) }
        loose_cells = raw_row.map { |cell| normalize_loose(cell) }

        seen = {}
        exact_cells.each_with_index do |label, idx|
          next if label.empty?

          if seen.key?(label)
            raise DuplicateHeaderError, "duplicate header #{raw_row[idx].to_s.inspect} detected in header row"
          end
          seen[label] = idx
        end

        col_exact_candidates = columns.map do |col|
          ([col.header, col.name.to_s] + col.aliases).map { |l| normalize_exact(l) }.reject(&:empty?).uniq
        end

        columns.each_with_index do |col, col_idx|
          exact_candidates = col_exact_candidates[col_idx]
          loose_candidates = exact_candidates.select { |c| c == normalize_loose(c) }
          other_exact_candidates = col_exact_candidates.each_with_index.with_object({}) do |(cands, j), acc|
            next if j == col_idx

            cands.each { |c| acc[c] = true }
          end
          matched_indices = exact_cells.each_index.select do |i|
            if !exact_cells[i].empty? && exact_candidates.include?(exact_cells[i])
              true
            elsif !loose_cells[i].empty? && loose_candidates.include?(loose_cells[i])
              !other_exact_candidates[exact_cells[i]]
            else
              false
            end
          end
          if matched_indices.size > 1
            labels = matched_indices.map { |i| raw_row[i].to_s }
            raise DuplicateHeaderError, "duplicate headers #{labels.inspect} matched schema column #{col.name.inspect}"
          end
        end
      end
      private_class_method :validate_duplicate_headers!

      def assign_pass(columns, cell_labels, col_map, used_indices, duplicate_headers: :last)
        indices = duplicate_headers == :last ? (cell_labels.size - 1).downto(0) : cell_labels.each_index
        columns.each do |col|
          next if col_map.key?(col.name)

          candidates = yield(col)
          next if candidates.empty?

          idx = indices.find do |i|
            !used_indices[i] && !cell_labels[i].empty? && candidates.include?(cell_labels[i])
          end
          unless idx.nil?
            col_map[col.name] = idx
            used_indices[idx] = true
          end
        end
      end
      private_class_method :assign_pass

      def normalize_exact(val)
        return "" if val.nil?

        text = Coercer.strip_invisible(Coercer.to_hankaku(val.to_s)).tr("\u00A0", " ")
        text = text.gsub(
          /(?<=[\p{Han}\p{Hiragana}\p{Katakana}ー])[ \t]*[\r\n]+[ \t]*|[ \t]*[\r\n]+[ \t]*(?=[\p{Han}\p{Hiragana}\p{Katakana}ー])/,
          ""
        )
        text.gsub(/[\r\n]+/, " ").gsub(/\s+/, " ").strip.downcase
      end
      private_class_method :normalize_exact

      def normalize_loose(val)
        text = normalize_exact(val)
        return "" if text.empty?

        text.sub(/(?:\s*[（(][^）)]*[）)])+\s*\z/, "").strip
      end
      private_class_method :normalize_loose
    end
    private_constant :HeaderMatcher
  end
end
