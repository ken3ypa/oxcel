use magnus::{prelude::*, Error, RArray, RHash, RString, Ruby, Value};
use rust_xlsxwriter::{
    Chart, ChartType, ConditionalFormat2ColorScale, ConditionalFormat3ColorScale,
    ConditionalFormatBlank, ConditionalFormatCell, ConditionalFormatCellRule,
    ConditionalFormatDataBar, ConditionalFormatDuplicate, ConditionalFormatFormula,
    ConditionalFormatText, ConditionalFormatTextRule, Format, Formula, Image, Table, TableColumn,
    TableStyle, Worksheet,
};

use crate::error::oxcel_err;
use crate::format::parse_color;

/// Computes Excel display width for a string with CJK full-width character awareness.
/// Full-width characters (Hiragana, Katakana, Kanji, Hangul, fullwidth forms) count as 2.0,
/// while ASCII / half-width characters count as 1.0. For multi-line text, returns the widest line.
pub fn cjk_display_width(text: &str) -> f64 {
    let mut max_line = 0.0_f64;
    for line in text.split('\n') {
        let mut width = 0.0_f64;
        for ch in line.chars() {
            if ch.is_control() || is_zero_width_char(ch) {
                continue;
            }
            width += if is_wide_char(ch) { 2.0 } else { 1.0 };
        }
        if width > max_line {
            max_line = width;
        }
    }
    max_line
}

fn is_zero_width_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
    )
}

fn is_wide_char(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x1100..=0x115F
            | 0x231A..=0x231B
            | 0x23E9..=0x23F3
            | 0x2600..=0x27BF
            | 0x2B50
            | 0x2B55
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    )
}

pub fn hash_get_str(ruby: &Ruby, hash: RHash, key: &str) -> Result<Option<Value>, Error> {
    if let Some(val) = hash.get(ruby.str_new(key)) {
        if !val.is_nil() {
            return Ok(Some(val));
        }
    }
    if let Some(val) = hash.get(ruby.to_symbol(key)) {
        if !val.is_nil() {
            return Ok(Some(val));
        }
    }
    Ok(None)
}

pub fn insert_image(
    ruby: &Ruby,
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    source: Value,
    is_bytes: bool,
    opts: RHash,
) -> Result<(), Error> {
    let mut image = if is_bytes {
        let rstr = RString::from_value(source).ok_or_else(|| {
            Error::new(ruby.exception_type_error(), "image bytes must be a String")
        })?;
        // SAFETY: We hold Ruby's GVL and immediately copy the bytes into Image::new_from_buffer
        // before any Ruby code or GC can execute.
        let slice = unsafe { rstr.as_slice() };
        Image::new_from_buffer(slice).map_err(|e| oxcel_err(ruby, e.to_string()))?
    } else {
        let path: String = magnus::TryConvert::try_convert(source)?;
        Image::new(&path).map_err(|e| oxcel_err(ruby, e.to_string()))?
    };

    if let Some(val) = hash_get_str(ruby, opts, "scale_width")? {
        let scale: f64 = magnus::TryConvert::try_convert(val)?;
        if !scale.is_finite() || scale <= 0.0 || scale > 1000.0 {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("scale_width must be a finite number in (0, 1000], got {scale}"),
            ));
        }
        image = image.set_scale_width(scale);
    }
    if let Some(val) = hash_get_str(ruby, opts, "scale_height")? {
        let scale: f64 = magnus::TryConvert::try_convert(val)?;
        if !scale.is_finite() || scale <= 0.0 || scale > 1000.0 {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("scale_height must be a finite number in (0, 1000], got {scale}"),
            ));
        }
        image = image.set_scale_height(scale);
    }
    if let Some(val) = hash_get_str(ruby, opts, "alt_text")? {
        let alt: String = magnus::TryConvert::try_convert(val)?;
        image = image.set_alt_text(&alt);
    }

    let fit_to_cell = hash_get_str(ruby, opts, "fit_to_cell")?
        .map(magnus::TryConvert::try_convert)
        .transpose()?
        .unwrap_or(false);

    if fit_to_cell {
        ws.insert_image_fit_to_cell(row, col, &image, true)
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
    } else {
        ws.insert_image(row, col, &image)
            .map_err(|e| oxcel_err(ruby, e.to_string()))?;
    }
    Ok(())
}

fn parse_table_style(ruby: &Ruby, name: &str) -> Result<TableStyle, Error> {
    match name {
        "none" => Ok(TableStyle::None),
        "light1" => Ok(TableStyle::Light1),
        "light2" => Ok(TableStyle::Light2),
        "light3" => Ok(TableStyle::Light3),
        "light9" => Ok(TableStyle::Light9),
        "medium1" => Ok(TableStyle::Medium1),
        "medium2" => Ok(TableStyle::Medium2),
        "medium3" => Ok(TableStyle::Medium3),
        "medium6" => Ok(TableStyle::Medium6),
        "medium9" => Ok(TableStyle::Medium9),
        "medium10" => Ok(TableStyle::Medium10),
        "dark1" => Ok(TableStyle::Dark1),
        "dark2" => Ok(TableStyle::Dark2),
        "dark9" => Ok(TableStyle::Dark9),
        other => Err(Error::new(
            ruby.exception_arg_error(),
            format!("unknown table style: {other:?}"),
        )),
    }
}

pub fn add_table(
    ruby: &Ruby,
    ws: &mut Worksheet,
    range: (u32, u16, u32, u16),
    opts: RHash,
    escape_formulas: bool,
) -> Result<(), Error> {
    let (first_row, first_col, last_row, last_col) = range;
    if first_row > last_row || first_col > last_col {
        return Err(Error::new(
            ruby.exception_arg_error(),
            "table range must have first_row <= last_row and first_col <= last_col",
        ));
    }
    let mut table = Table::new();

    if let Some(val) = hash_get_str(ruby, opts, "name")? {
        let name: String = magnus::TryConvert::try_convert(val)?;
        table = table.set_name(&name);
    }
    if let Some(val) = hash_get_str(ruby, opts, "style")? {
        let style_name: String = magnus::TryConvert::try_convert(val)?;
        table = table.set_style(parse_table_style(ruby, &style_name)?);
    }
    if let Some(val) = hash_get_str(ruby, opts, "total_row")? {
        let enabled: bool = magnus::TryConvert::try_convert(val)?;
        table = table.set_total_row(enabled);
    }
    if let Some(val) = hash_get_str(ruby, opts, "banded_rows")? {
        let enabled: bool = magnus::TryConvert::try_convert(val)?;
        table = table.set_banded_rows(enabled);
    }
    if let Some(val) = hash_get_str(ruby, opts, "autofilter")? {
        let enabled: bool = magnus::TryConvert::try_convert(val)?;
        table = table.set_autofilter(enabled);
    }
    if let Some(val) = hash_get_str(ruby, opts, "header_row")? {
        let enabled: bool = magnus::TryConvert::try_convert(val)?;
        table = table.set_header_row(enabled);
    }
    if let Some(val) = hash_get_str(ruby, opts, "headers")? {
        let arr = RArray::from_value(val).ok_or_else(|| {
            Error::new(
                ruby.exception_type_error(),
                "table headers must be an Array",
            )
        })?;
        let col_span = usize::from(last_col - first_col) + 1;
        if arr.len() > col_span {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!(
                    "table headers count ({}) exceeds table column span ({col_span})",
                    arr.len()
                ),
            ));
        }
        let mut columns = Vec::with_capacity(arr.len());
        for item in arr {
            let caption: String = item.funcall("to_s", ())?;
            let safe_caption = if escape_formulas
                && matches!(
                    caption.as_bytes().first(),
                    Some(b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r' | b'\n')
                ) {
                format!("'{caption}")
            } else {
                caption
            };
            columns.push(TableColumn::new().set_header(safe_caption));
        }
        table = table.set_columns(&columns);
    }

    ws.add_table(first_row, first_col, last_row, last_col, &table)
        .map_err(|e| oxcel_err(ruby, e.to_string()))?;
    Ok(())
}

fn parse_chart_type(ruby: &Ruby, name: &str) -> Result<ChartType, Error> {
    match name {
        "area" => Ok(ChartType::Area),
        "area_stacked" => Ok(ChartType::AreaStacked),
        "bar" => Ok(ChartType::Bar),
        "bar_stacked" => Ok(ChartType::BarStacked),
        "column" => Ok(ChartType::Column),
        "column_stacked" => Ok(ChartType::ColumnStacked),
        "line" => Ok(ChartType::Line),
        "pie" => Ok(ChartType::Pie),
        "doughnut" => Ok(ChartType::Doughnut),
        "scatter" => Ok(ChartType::Scatter),
        "radar" => Ok(ChartType::Radar),
        other => Err(Error::new(
            ruby.exception_arg_error(),
            format!("unknown chart type: {other:?}"),
        )),
    }
}

pub fn insert_chart(
    ruby: &Ruby,
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    opts: RHash,
) -> Result<(), Error> {
    let type_val = hash_get_str(ruby, opts, "type")?
        .ok_or_else(|| Error::new(ruby.exception_arg_error(), "chart :type option is required"))?;
    let type_name: String = magnus::TryConvert::try_convert(type_val)?;
    let mut chart = Chart::new(parse_chart_type(ruby, &type_name)?);

    if let Some(val) = hash_get_str(ruby, opts, "title")? {
        let title: String = magnus::TryConvert::try_convert(val)?;
        chart.title().set_name(&title);
    }
    if let Some(val) = hash_get_str(ruby, opts, "width")? {
        let raw_w: i64 = magnus::TryConvert::try_convert(val)?;
        if raw_w <= 0 || raw_w > i64::from(u32::MAX) {
            return Err(Error::new(
                ruby.exception_arg_error(),
                "chart :width must be > 0",
            ));
        }
        let width = u32::try_from(raw_w).unwrap_or(1);
        chart.set_width(width);
    }
    if let Some(val) = hash_get_str(ruby, opts, "height")? {
        let raw_h: i64 = magnus::TryConvert::try_convert(val)?;
        if raw_h <= 0 || raw_h > i64::from(u32::MAX) {
            return Err(Error::new(
                ruby.exception_arg_error(),
                "chart :height must be > 0",
            ));
        }
        let height = u32::try_from(raw_h).unwrap_or(1);
        chart.set_height(height);
    }

    let series_val = hash_get_str(ruby, opts, "series")?.ok_or_else(|| {
        Error::new(
            ruby.exception_arg_error(),
            "chart :series option is required",
        )
    })?;
    let series_arr = RArray::from_value(series_val).ok_or_else(|| {
        Error::new(
            ruby.exception_type_error(),
            "chart :series must be an Array",
        )
    })?;
    if series_arr.is_empty() {
        return Err(Error::new(
            ruby.exception_arg_error(),
            "chart :series cannot be empty",
        ));
    }
    for entry in series_arr {
        let entry_hash = RHash::from_value(entry).ok_or_else(|| {
            Error::new(
                ruby.exception_type_error(),
                "each chart series must be a Hash",
            )
        })?;
        let values_val = hash_get_str(ruby, entry_hash, "values")?.ok_or_else(|| {
            Error::new(
                ruby.exception_arg_error(),
                "each chart series requires :values",
            )
        })?;
        let values_ref: String = magnus::TryConvert::try_convert(values_val)?;
        if values_ref.trim().is_empty() {
            return Err(Error::new(
                ruby.exception_arg_error(),
                "chart series :values cannot be empty",
            ));
        }
        let series = chart.add_series();
        series.set_values(values_ref.as_str());
        if let Some(cat_val) = hash_get_str(ruby, entry_hash, "categories")? {
            let cat_ref: String = magnus::TryConvert::try_convert(cat_val)?;
            series.set_categories(cat_ref.as_str());
        }
        if let Some(name_val) = hash_get_str(ruby, entry_hash, "name")? {
            let name_str: String = magnus::TryConvert::try_convert(name_val)?;
            series.set_name(name_str.as_str());
        }
    }

    ws.insert_chart(row, col, &chart)
        .map_err(|e| oxcel_err(ruby, e.to_string()))?;
    Ok(())
}

fn extract_finite_f64(ruby: &Ruby, val: Value, label: &str) -> Result<f64, Error> {
    let num: f64 = magnus::TryConvert::try_convert(val)?;
    if !num.is_finite() {
        return Err(Error::new(
            ruby.exception_arg_error(),
            format!("conditional format :{label} must be a finite number, got {num}"),
        ));
    }
    Ok(num)
}

pub fn add_conditional_format(
    ruby: &Ruby,
    ws: &mut Worksheet,
    formats: &[Format],
    range: (u32, u16, u32, u16),
    opts: RHash,
) -> Result<(), Error> {
    let (first_row, first_col, last_row, last_col) = range;
    if first_row > last_row || first_col > last_col {
        return Err(Error::new(
            ruby.exception_arg_error(),
            "conditional format range must have first_row <= last_row and first_col <= last_col",
        ));
    }
    let type_val = hash_get_str(ruby, opts, "type")?.ok_or_else(|| {
        Error::new(
            ruby.exception_arg_error(),
            "conditional format :type option is required",
        )
    })?;
    let cf_type: String = magnus::TryConvert::try_convert(type_val)?;

    let resolve_fmt = |ruby: &Ruby| -> Result<Option<Format>, Error> {
        let Some(val) = hash_get_str(ruby, opts, "format_id")? else {
            return Ok(None);
        };
        let id: usize = magnus::TryConvert::try_convert(val)?;
        let fmt = formats.get(id).cloned().ok_or_else(|| {
            Error::new(
                ruby.exception_arg_error(),
                format!("invalid format_id: {id}"),
            )
        })?;
        Ok(Some(fmt))
    };

    match cf_type.as_str() {
        "cell" => {
            let criteria_val = hash_get_str(ruby, opts, "criteria")?.ok_or_else(|| {
                Error::new(
                    ruby.exception_arg_error(),
                    "cell conditional format requires :criteria",
                )
            })?;
            let criteria: String = magnus::TryConvert::try_convert(criteria_val)?;
            let val_opt = hash_get_str(ruby, opts, "value")?;
            let mut cf = if matches!(criteria.as_str(), "between" | "not_between") {
                let lo = extract_finite_f64(
                    ruby,
                    hash_get_str(ruby, opts, "min_value")?.ok_or_else(|| {
                        Error::new(
                            ruby.exception_arg_error(),
                            format!("{criteria} requires :min_value"),
                        )
                    })?,
                    "min_value",
                )?;
                let hi = extract_finite_f64(
                    ruby,
                    hash_get_str(ruby, opts, "max_value")?.ok_or_else(|| {
                        Error::new(
                            ruby.exception_arg_error(),
                            format!("{criteria} requires :max_value"),
                        )
                    })?,
                    "max_value",
                )?;
                if lo > hi {
                    return Err(Error::new(
                        ruby.exception_arg_error(),
                        format!("{criteria} requires min_value ({lo}) <= max_value ({hi})"),
                    ));
                }
                let rule = if criteria == "between" {
                    ConditionalFormatCellRule::Between(lo, hi)
                } else {
                    ConditionalFormatCellRule::NotBetween(lo, hi)
                };
                ConditionalFormatCell::new().set_rule(rule)
            } else if let Some(val_str) = val_opt.and_then(RString::from_value) {
                let s = val_str.to_string()?;
                let rule = match criteria.as_str() {
                    "equal_to" | "equal" => ConditionalFormatCellRule::EqualTo(s),
                    "not_equal_to" | "not_equal" => ConditionalFormatCellRule::NotEqualTo(s),
                    "greater_than" => ConditionalFormatCellRule::GreaterThan(s),
                    "greater_than_or_equal_to" => {
                        ConditionalFormatCellRule::GreaterThanOrEqualTo(s)
                    }
                    "less_than" => ConditionalFormatCellRule::LessThan(s),
                    "less_than_or_equal_to" => ConditionalFormatCellRule::LessThanOrEqualTo(s),
                    other => {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            format!("unsupported string cell criteria: {other:?}"),
                        ));
                    }
                };
                ConditionalFormatCell::new().set_rule(rule)
            } else {
                let rule = match criteria.as_str() {
                    "equal_to" | "equal" => {
                        let v = extract_finite_f64(
                            ruby,
                            val_opt.ok_or_else(|| {
                                Error::new(
                                    ruby.exception_arg_error(),
                                    "conditional format requires :value",
                                )
                            })?,
                            "value",
                        )?;
                        ConditionalFormatCellRule::EqualTo(v)
                    }
                    "not_equal_to" | "not_equal" => {
                        let v = extract_finite_f64(
                            ruby,
                            val_opt.ok_or_else(|| {
                                Error::new(
                                    ruby.exception_arg_error(),
                                    "conditional format requires :value",
                                )
                            })?,
                            "value",
                        )?;
                        ConditionalFormatCellRule::NotEqualTo(v)
                    }
                    "greater_than" => {
                        let v = extract_finite_f64(
                            ruby,
                            val_opt.ok_or_else(|| {
                                Error::new(
                                    ruby.exception_arg_error(),
                                    "conditional format requires :value",
                                )
                            })?,
                            "value",
                        )?;
                        ConditionalFormatCellRule::GreaterThan(v)
                    }
                    "greater_than_or_equal_to" => {
                        let v = extract_finite_f64(
                            ruby,
                            val_opt.ok_or_else(|| {
                                Error::new(
                                    ruby.exception_arg_error(),
                                    "conditional format requires :value",
                                )
                            })?,
                            "value",
                        )?;
                        ConditionalFormatCellRule::GreaterThanOrEqualTo(v)
                    }
                    "less_than" => {
                        let v = extract_finite_f64(
                            ruby,
                            val_opt.ok_or_else(|| {
                                Error::new(
                                    ruby.exception_arg_error(),
                                    "conditional format requires :value",
                                )
                            })?,
                            "value",
                        )?;
                        ConditionalFormatCellRule::LessThan(v)
                    }
                    "less_than_or_equal_to" => {
                        let v = extract_finite_f64(
                            ruby,
                            val_opt.ok_or_else(|| {
                                Error::new(
                                    ruby.exception_arg_error(),
                                    "conditional format requires :value",
                                )
                            })?,
                            "value",
                        )?;
                        ConditionalFormatCellRule::LessThanOrEqualTo(v)
                    }
                    other => {
                        return Err(Error::new(
                            ruby.exception_arg_error(),
                            format!("unknown cell criteria: {other:?}"),
                        ));
                    }
                };
                ConditionalFormatCell::new().set_rule(rule)
            };
            if let Some(fmt) = resolve_fmt(ruby)? {
                cf = cf.set_format(fmt);
            }
            ws.add_conditional_format(first_row, first_col, last_row, last_col, &cf)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        }
        "text" => {
            let criteria: String = magnus::TryConvert::try_convert(
                hash_get_str(ruby, opts, "criteria")?.ok_or_else(|| {
                    Error::new(
                        ruby.exception_arg_error(),
                        "text conditional format requires :criteria",
                    )
                })?,
            )?;
            let value: String = magnus::TryConvert::try_convert(
                hash_get_str(ruby, opts, "value")?.ok_or_else(|| {
                    Error::new(
                        ruby.exception_arg_error(),
                        "text conditional format requires :value",
                    )
                })?,
            )?;
            if value.is_empty() {
                return Err(Error::new(
                    ruby.exception_arg_error(),
                    "text conditional format :value cannot be empty",
                ));
            }
            let rule = match criteria.as_str() {
                "contains" => ConditionalFormatTextRule::Contains(value),
                "does_not_contain" | "not_contains" => {
                    ConditionalFormatTextRule::DoesNotContain(value)
                }
                "begins_with" => ConditionalFormatTextRule::BeginsWith(value),
                "ends_with" => ConditionalFormatTextRule::EndsWith(value),
                other => {
                    return Err(Error::new(
                        ruby.exception_arg_error(),
                        format!("unknown text criteria: {other:?}"),
                    ));
                }
            };
            let mut cf = ConditionalFormatText::new().set_rule(rule);
            if let Some(fmt) = resolve_fmt(ruby)? {
                cf = cf.set_format(fmt);
            }
            ws.add_conditional_format(first_row, first_col, last_row, last_col, &cf)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        }
        "formula" => {
            let expr: String = magnus::TryConvert::try_convert(
                hash_get_str(ruby, opts, "formula")?.ok_or_else(|| {
                    Error::new(
                        ruby.exception_arg_error(),
                        "formula conditional format requires :formula",
                    )
                })?,
            )?;
            if expr.trim().is_empty() {
                return Err(Error::new(
                    ruby.exception_arg_error(),
                    "formula conditional format :formula cannot be empty",
                ));
            }
            let mut cf = ConditionalFormatFormula::new().set_rule(Formula::new(expr));
            if let Some(fmt) = resolve_fmt(ruby)? {
                cf = cf.set_format(fmt);
            }
            ws.add_conditional_format(first_row, first_col, last_row, last_col, &cf)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        }
        "data_bar" => {
            let mut cf = ConditionalFormatDataBar::new();
            if let Some(val) = hash_get_str(ruby, opts, "bar_color")? {
                let hex: String = magnus::TryConvert::try_convert(val)?;
                cf = cf.set_fill_color(parse_color(ruby, &hex)?);
            }
            ws.add_conditional_format(first_row, first_col, last_row, last_col, &cf)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        }
        "two_color_scale" => {
            let mut cf = ConditionalFormat2ColorScale::new();
            if let Some(val) = hash_get_str(ruby, opts, "min_color")? {
                let hex: String = magnus::TryConvert::try_convert(val)?;
                cf = cf.set_minimum_color(parse_color(ruby, &hex)?);
            }
            if let Some(val) = hash_get_str(ruby, opts, "max_color")? {
                let hex: String = magnus::TryConvert::try_convert(val)?;
                cf = cf.set_maximum_color(parse_color(ruby, &hex)?);
            }
            ws.add_conditional_format(first_row, first_col, last_row, last_col, &cf)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        }
        "three_color_scale" => {
            let mut cf = ConditionalFormat3ColorScale::new();
            if let Some(val) = hash_get_str(ruby, opts, "min_color")? {
                let hex: String = magnus::TryConvert::try_convert(val)?;
                cf = cf.set_minimum_color(parse_color(ruby, &hex)?);
            }
            if let Some(val) = hash_get_str(ruby, opts, "mid_color")? {
                let hex: String = magnus::TryConvert::try_convert(val)?;
                cf = cf.set_midpoint_color(parse_color(ruby, &hex)?);
            }
            if let Some(val) = hash_get_str(ruby, opts, "max_color")? {
                let hex: String = magnus::TryConvert::try_convert(val)?;
                cf = cf.set_maximum_color(parse_color(ruby, &hex)?);
            }
            ws.add_conditional_format(first_row, first_col, last_row, last_col, &cf)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        }
        "duplicate" => {
            let mut cf = ConditionalFormatDuplicate::new();
            if let Some(fmt) = resolve_fmt(ruby)? {
                cf = cf.set_format(fmt);
            }
            ws.add_conditional_format(first_row, first_col, last_row, last_col, &cf)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        }
        "blank" => {
            let mut cf = ConditionalFormatBlank::new();
            if let Some(fmt) = resolve_fmt(ruby)? {
                cf = cf.set_format(fmt);
            }
            ws.add_conditional_format(first_row, first_col, last_row, last_col, &cf)
                .map_err(|e| oxcel_err(ruby, e.to_string()))?;
        }
        other => {
            return Err(Error::new(
                ruby.exception_arg_error(),
                format!("unknown conditional format type: {other:?}"),
            ));
        }
    }

    Ok(())
}
