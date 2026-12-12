use std::collections::HashMap;

use magnus::{
    prelude::*, r_hash::ForEach, Error, Float, Integer, RArray, RHash, RString, Ruby, Value,
};
use oxcel_core::template::{
    normalize_template_float, render_template_with_policy, TemplateError, TemplateVal,
};
use oxcel_core::value::{
    is_safe_excel_i64, ExcelStringPolicy, LargeIntegerPolicy, MAX_SAFE_EXCEL_INTEGER,
};

use crate::error::{
    data_loss_err, emit_warning, file_err, oxcel_err, parse_large_integer_policy,
    parse_truncate_policy,
};
use crate::gvl::without_gvl_checked;

fn value_to_template_val(
    ruby: &Ruby,
    val: Value,
    large_integers: LargeIntegerPolicy,
) -> Result<TemplateVal, Error> {
    if val.is_nil() {
        return Ok(TemplateVal::Empty);
    }
    if val.is_kind_of(ruby.class_true_class()) {
        return Ok(TemplateVal::Bool(true));
    }
    if val.is_kind_of(ruby.class_false_class()) {
        return Ok(TemplateVal::Bool(false));
    }
    if let Some(int_val) = Integer::from_value(val) {
        match int_val.to_i64() {
            Ok(i) if is_safe_excel_i64(i) => {
                return Ok(TemplateVal::Int(i));
            }
            Ok(i) => match large_integers {
                LargeIntegerPolicy::Float => return Ok(TemplateVal::Int(i)),
                LargeIntegerPolicy::String => return Ok(TemplateVal::RawStr(i.to_string())),
                LargeIntegerPolicy::Raise => {
                    return Err(data_loss_err(
                        ruby,
                        format!(
                            "integer {i} exceeds IEEE 754 exact integer limit (2^53 = {MAX_SAFE_EXCEL_INTEGER}); use large_integers: :string to store as text or :float to allow rounding"
                        ),
                    ));
                }
            },
            Err(_) => match large_integers {
                LargeIntegerPolicy::Float => {
                    let bits: usize = val.funcall("bit_length", ())?;
                    if bits <= 1023 {
                        let num: f64 = val.funcall("to_f", ())?;
                        if num.is_finite() {
                            return Ok(normalize_template_float(num));
                        }
                    }
                    let s: String = val.funcall("to_s", ())?;
                    return Ok(TemplateVal::RawStr(s));
                }
                LargeIntegerPolicy::String => {
                    let s: String = val.funcall("to_s", ())?;
                    return Ok(TemplateVal::RawStr(s));
                }
                LargeIntegerPolicy::Raise => {
                    let s: String = val.funcall("to_s", ())?;
                    return Err(data_loss_err(
                        ruby,
                        format!(
                            "integer {s} exceeds IEEE 754 exact integer limit (2^53 = {MAX_SAFE_EXCEL_INTEGER}); use large_integers: :string to store as text or :float to allow rounding"
                        ),
                    ));
                }
            },
        }
    }
    if let Some(flt_val) = Float::from_value(val) {
        return Ok(normalize_template_float(flt_val.to_f64()));
    }
    if val.is_kind_of(ruby.class_numeric()) {
        if let Ok(num) = val.funcall::<_, _, f64>("to_f", ()) {
            return Ok(normalize_template_float(num));
        }
    }
    let s: String = val.funcall("to_s", ())?;
    Ok(TemplateVal::Str(s))
}

pub fn render_template_bytes(
    ruby: &Ruby,
    template_bytes: RString,
    scalars_hash: RHash,
    tables_hash: RHash,
    escape_formulas: bool,
    large_integers: String,
    on_truncate: String,
) -> Result<RString, Error> {
    let large_int_policy = parse_large_integer_policy(ruby, &large_integers)?;
    let truncate_policy = parse_truncate_policy(ruby, &on_truncate)?;
    let string_policy = ExcelStringPolicy::with_truncate(escape_formulas, truncate_policy);

    // SAFETY: We hold Ruby's GVL and immediately copy the bytes into an owned Vec<u8>.
    let raw_bytes = unsafe { template_bytes.as_slice().to_vec() };

    let mut scalars: HashMap<String, TemplateVal> = HashMap::new();
    scalars_hash.foreach(|k: String, v: Value| {
        scalars.insert(k, value_to_template_val(ruby, v, large_int_policy)?);
        Ok(ForEach::Continue)
    })?;

    let mut tables: HashMap<String, Vec<HashMap<String, TemplateVal>>> = HashMap::new();
    tables_hash.foreach(|table_name: String, rows_val: Value| {
        let rows_arr = RArray::from_value(rows_val).ok_or_else(|| {
            Error::new(
                ruby.exception_type_error(),
                format!("template table {table_name:?} must be an Array of Hashes"),
            )
        })?;
        let mut parsed_rows = Vec::with_capacity(rows_arr.len());
        for row_val in rows_arr {
            let row_hash = RHash::from_value(row_val).ok_or_else(|| {
                Error::new(
                    ruby.exception_type_error(),
                    format!("each row in template table {table_name:?} must be a Hash"),
                )
            })?;
            let mut row_map = HashMap::new();
            row_hash.foreach(|col_k: String, col_v: Value| {
                row_map.insert(col_k, value_to_template_val(ruby, col_v, large_int_policy)?);
                Ok(ForEach::Continue)
            })?;
            parsed_rows.push(row_map);
        }
        tables.insert(table_name, parsed_rows);
        Ok(ForEach::Continue)
    })?;

    let (output, warnings) = without_gvl_checked(ruby, move || {
        render_template_with_policy(raw_bytes, &scalars, &tables, string_policy)
    })?
    .map_err(|err| match err {
        TemplateError::InvalidZip(_) => file_err(ruby, err.to_string()),
        TemplateError::Render(_) => oxcel_err(ruby, err.to_string()),
        TemplateError::DataLoss(_) => data_loss_err(ruby, err.to_string()),
    })?;

    for warning in warnings {
        emit_warning(ruby, &warning)?;
    }

    Ok(ruby.str_from_slice(&output))
}
