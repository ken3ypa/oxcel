use magnus::{prelude::*, r_hash::ForEach, Error, RHash, Ruby, Value};
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, FormatUnderline};

pub fn parse_color_hex(hex: &str) -> Result<Color, String> {
    let clean = hex.strip_prefix('#').unwrap_or(hex);
    let expanded: String;
    let hex6 = match clean.as_bytes() {
        bytes if bytes.len() == 6 && bytes.iter().all(u8::is_ascii_hexdigit) => clean,
        &[r, g, b] if r.is_ascii_hexdigit() && g.is_ascii_hexdigit() && b.is_ascii_hexdigit() => {
            let (r, g, b) = (char::from(r), char::from(g), char::from(b));
            expanded = format!("{r}{r}{g}{g}{b}{b}");
            expanded.as_str()
        }
        _ => {
            return Err(format!(
                "invalid hex color: {hex:?} (expected 6-digit '#RRGGBB' or 3-digit '#RGB')"
            ));
        }
    };
    let rgb = u32::from_str_radix(hex6, 16).map_err(|_| {
        format!("invalid hex color: {hex:?} (expected 6-digit '#RRGGBB' or 3-digit '#RGB')")
    })?;
    Ok(Color::RGB(rgb))
}

pub fn parse_color(ruby: &Ruby, hex: &str) -> Result<Color, Error> {
    parse_color_hex(hex).map_err(|msg| Error::new(ruby.exception_arg_error(), msg))
}

pub fn parse_border(ruby: &Ruby, b: &str) -> Result<FormatBorder, Error> {
    match b {
        "none" => Ok(FormatBorder::None),
        "thin" => Ok(FormatBorder::Thin),
        "medium" => Ok(FormatBorder::Medium),
        "thick" => Ok(FormatBorder::Thick),
        "dashed" => Ok(FormatBorder::Dashed),
        "medium_dashed" => Ok(FormatBorder::MediumDashed),
        "dotted" => Ok(FormatBorder::Dotted),
        "double" => Ok(FormatBorder::Double),
        "hair" => Ok(FormatBorder::Hair),
        "dash_dot" => Ok(FormatBorder::DashDot),
        "medium_dash_dot" => Ok(FormatBorder::MediumDashDot),
        "dash_dot_dot" => Ok(FormatBorder::DashDotDot),
        "medium_dash_dot_dot" => Ok(FormatBorder::MediumDashDotDot),
        "slant_dash_dot" => Ok(FormatBorder::SlantDashDot),
        other => Err(Error::new(
            ruby.exception_arg_error(),
            format!("unknown border: {other:?}"),
        )),
    }
}

pub fn parse_align(ruby: &Ruby, a: &str) -> Result<FormatAlign, Error> {
    match a {
        "general" => Ok(FormatAlign::General),
        "left" => Ok(FormatAlign::Left),
        "center" => Ok(FormatAlign::Center),
        "right" => Ok(FormatAlign::Right),
        "justify" => Ok(FormatAlign::Justify),
        "fill" => Ok(FormatAlign::Fill),
        "center_across" => Ok(FormatAlign::CenterAcross),
        "distributed" => Ok(FormatAlign::Distributed),
        other => Err(Error::new(
            ruby.exception_arg_error(),
            format!("unknown align: {other:?}"),
        )),
    }
}

pub fn parse_valign(ruby: &Ruby, a: &str) -> Result<FormatAlign, Error> {
    match a {
        "top" => Ok(FormatAlign::Top),
        "center" | "vcenter" | "middle" => Ok(FormatAlign::VerticalCenter),
        "bottom" => Ok(FormatAlign::Bottom),
        "justify" | "vjustify" => Ok(FormatAlign::VerticalJustify),
        "distributed" | "vdistributed" => Ok(FormatAlign::VerticalDistributed),
        other => Err(Error::new(
            ruby.exception_arg_error(),
            format!("unknown valign: {other:?}"),
        )),
    }
}

pub fn build_format(ruby: &Ruby, opts: RHash) -> Result<(Format, bool), Error> {
    let mut fmt = Format::new();
    let mut has_num_format = false;
    let mut align_opt: Option<FormatAlign> = None;
    let mut valign_opt: Option<FormatAlign> = None;
    let mut border_all: Option<FormatBorder> = None;
    let mut border_top: Option<FormatBorder> = None;
    let mut border_bottom: Option<FormatBorder> = None;
    let mut border_left: Option<FormatBorder> = None;
    let mut border_right: Option<FormatBorder> = None;
    opts.foreach(|k: String, v: Value| {
        if v.is_nil() {
            return Ok(ForEach::Continue);
        }
        let current = std::mem::take(&mut fmt);
        let next = match k.as_str() {
            "bold" => {
                if magnus::TryConvert::try_convert(v)? {
                    current.set_bold()
                } else {
                    current
                }
            }
            "italic" => {
                if magnus::TryConvert::try_convert(v)? {
                    current.set_italic()
                } else {
                    current
                }
            }
            "strikethrough" => {
                if magnus::TryConvert::try_convert(v)? {
                    current.set_font_strikethrough()
                } else {
                    current
                }
            }
            "underline" => {
                if v.is_kind_of(ruby.class_true_class()) {
                    current.set_underline(FormatUnderline::Single)
                } else if v.is_kind_of(ruby.class_false_class()) {
                    current
                } else {
                    let u: String = magnus::TryConvert::try_convert(v)?;
                    let ul = match u.as_str() {
                        "none" => FormatUnderline::None,
                        "single" => FormatUnderline::Single,
                        "double" => FormatUnderline::Double,
                        "single_accounting" => FormatUnderline::SingleAccounting,
                        "double_accounting" => FormatUnderline::DoubleAccounting,
                        other => {
                            return Err(Error::new(
                                ruby.exception_arg_error(),
                                format!("unknown underline: {other:?}"),
                            ));
                        }
                    };
                    current.set_underline(ul)
                }
            }
            "font_size" => {
                let sz: f64 = magnus::TryConvert::try_convert(v)?;
                if !sz.is_finite() || !(1.0..=409.0).contains(&sz) {
                    return Err(Error::new(
                        ruby.exception_arg_error(),
                        format!("font_size must be a finite number in 1..=409, got {sz}"),
                    ));
                }
                current.set_font_size(sz)
            }
            "font_name" => {
                let name: String = magnus::TryConvert::try_convert(v)?;
                if name.is_empty() {
                    return Err(Error::new(
                        ruby.exception_arg_error(),
                        "font_name cannot be empty",
                    ));
                }
                current.set_font_name(&name)
            }
            "font_color" => {
                let c: String = magnus::TryConvert::try_convert(v)?;
                current.set_font_color(parse_color(ruby, &c)?)
            }
            "bg_color" => {
                let c: String = magnus::TryConvert::try_convert(v)?;
                current.set_background_color(parse_color(ruby, &c)?)
            }
            "num_format" => {
                let nf: String = magnus::TryConvert::try_convert(v)?;
                if nf.is_empty() {
                    current
                } else {
                    has_num_format = true;
                    current.set_num_format(&nf)
                }
            }
            "align" => {
                let a: String = magnus::TryConvert::try_convert(v)?;
                align_opt = Some(parse_align(ruby, &a)?);
                current
            }
            "valign" => {
                let a: String = magnus::TryConvert::try_convert(v)?;
                valign_opt = Some(parse_valign(ruby, &a)?);
                current
            }
            "border" => {
                let b: String = magnus::TryConvert::try_convert(v)?;
                border_all = Some(parse_border(ruby, &b)?);
                current
            }
            "border_top" => {
                let b: String = magnus::TryConvert::try_convert(v)?;
                border_top = Some(parse_border(ruby, &b)?);
                current
            }
            "border_bottom" => {
                let b: String = magnus::TryConvert::try_convert(v)?;
                border_bottom = Some(parse_border(ruby, &b)?);
                current
            }
            "border_left" => {
                let b: String = magnus::TryConvert::try_convert(v)?;
                border_left = Some(parse_border(ruby, &b)?);
                current
            }
            "border_right" => {
                let b: String = magnus::TryConvert::try_convert(v)?;
                border_right = Some(parse_border(ruby, &b)?);
                current
            }
            "border_color" => {
                let c: String = magnus::TryConvert::try_convert(v)?;
                current.set_border_color(parse_color(ruby, &c)?)
            }
            "text_wrap" => {
                if magnus::TryConvert::try_convert(v)? {
                    current.set_text_wrap()
                } else {
                    current
                }
            }
            "shrink" => {
                if magnus::TryConvert::try_convert(v)? {
                    current.set_shrink()
                } else {
                    current
                }
            }
            "indent" => {
                let raw_ind: i64 = magnus::TryConvert::try_convert(v)?;
                if !(0..=250).contains(&raw_ind) {
                    return Err(Error::new(
                        ruby.exception_arg_error(),
                        format!("indent must be in 0..=250, got {raw_ind}"),
                    ));
                }
                let ind = u8::try_from(raw_ind).unwrap_or(0);
                current.set_indent(ind)
            }
            "rotation" => {
                let raw_rot: i64 = magnus::TryConvert::try_convert(v)?;
                if !((-90..=90).contains(&raw_rot) || raw_rot == 270) {
                    return Err(Error::new(
                        ruby.exception_arg_error(),
                        format!("rotation must be in -90..=90 or 270, got {raw_rot}"),
                    ));
                }
                let rot = i16::try_from(raw_rot).unwrap_or(0);
                current.set_rotation(rot)
            }
            other => {
                return Err(Error::new(
                    ruby.exception_arg_error(),
                    format!("unknown format option: {other:?}"),
                ));
            }
        };
        fmt = next;
        Ok(ForEach::Continue)
    })?;
    if let Some(a) = align_opt {
        fmt = fmt.set_align(a);
    }
    if let Some(va) = valign_opt {
        fmt = fmt.set_align(va);
    }
    if let Some(b) = border_all {
        fmt = fmt.set_border(b);
    }
    if let Some(b) = border_top {
        fmt = fmt.set_border_top(b);
    }
    if let Some(b) = border_bottom {
        fmt = fmt.set_border_bottom(b);
    }
    if let Some(b) = border_left {
        fmt = fmt.set_border_left(b);
    }
    if let Some(b) = border_right {
        fmt = fmt.set_border_right(b);
    }
    Ok((fmt, has_num_format))
}
