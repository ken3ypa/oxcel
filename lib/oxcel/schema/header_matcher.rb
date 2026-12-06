# frozen_string_literal: true

module Oxcel
  module Schema
    module HeaderMatcher
      AUTO_HEADER_SCAN_LIMIT = 15

      module_function

      def locate(reader, target_sheet, config, columns)
        if config.header_row.is_a?(Integer)
          locate_fixed_row(reader, target_sheet, config, columns)
        else
          locate_auto_row(reader, target_sheet, config, columns)
        end
      end

      def match_row(raw_row, columns)
        exact_cells = raw_row.map { |cell| normalize_exact(cell) }
        loose_cells = raw_row.map { |cell| normalize_loose(cell) }
        col_map = {}
        used_indices = {}

        assign_pass(columns, exact_cells, col_map, used_indices) do |col|
          [normalize_exact(col.header)].reject(&:empty?)
        end
        assign_pass(columns, exact_cells, col_map, used_indices) do |col|
          ([col.name.to_s] + col.aliases).map { |label| normalize_exact(label) }.reject(&:empty?).uniq
        end
        assign_pass(columns, loose_cells, col_map, used_indices) do |col|
          exact = normalize_exact(col.header)
          exact == normalize_loose(col.header) ? [exact].reject(&:empty?) : []
        end
        assign_pass(columns, loose_cells, col_map, used_indices) do |col|
          ([col.name.to_s] + col.aliases).filter_map do |label|
            exact = normalize_exact(label)
            exact == normalize_loose(label) && !exact.empty? ? exact : nil
          end.uniq
        end

        col_map
      end

      def locate_fixed_row(reader, target_sheet, config, columns)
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

          return [target_line, match_row(raw_row, columns)]
        end
        [nil, {}]
      end
      private_class_method :locate_fixed_row

      def locate_auto_row(reader, target_sheet, config, columns)
        best_line = nil
        best_map = {}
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

          matched = match_row(raw_row, columns)
          if matched.size > best_map.size
            best_line = line_num
            best_map = matched
            break if best_map.size == columns.size
          end
        end
        [best_line, best_map]
      end
      private_class_method :locate_auto_row

      def assign_pass(columns, cell_labels, col_map, used_indices)
        columns.each do |col|
          next if col_map.key?(col.name)

          candidates = yield(col)
          next if candidates.empty?

          idx = cell_labels.each_index.find do |i|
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

        Coercer.to_hankaku(val.to_s).tr("\u00A0", " ").gsub(/[\r\n]+/, " ").gsub(/\s+/, " ").strip.downcase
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
