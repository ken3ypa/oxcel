mod error;
mod format;
mod gvl;
mod reader;
mod rich;
mod template;
mod writer;

use magnus::{function, method, prelude::*, Error, Ruby};

use reader::NativeReader;
use writer::NativeWriter;

#[magnus::init]
fn init(ruby: &Ruby) -> Result<(), Error> {
    let module = ruby.define_module("Oxcel")?;

    let err_cls = module.define_error("Error", ruby.exception_standard_error())?;
    module.define_error("FileError", err_cls)?;
    module.define_error("ClosedWorkbookError", err_cls)?;
    module.define_error("DataLossError", err_cls)?;
    module.define_error("DuplicateHeaderError", err_cls)?;
    module.define_error("SheetNotFoundError", err_cls)?;
    module.define_error("RowLimitError", err_cls)?;

    let reader_cls = module.define_class("NativeReader", ruby.class_object())?;
    reader_cls.undef_default_alloc_func();
    reader_cls.define_singleton_method("open", function!(NativeReader::open, 4))?;
    reader_cls.define_singleton_method("open_bytes", function!(NativeReader::open_bytes, 4))?;
    reader_cls.define_method("close", method!(NativeReader::close, 0))?;
    reader_cls.define_method("closed?", method!(NativeReader::is_closed, 0))?;
    reader_cls.define_method("sheet_names", method!(NativeReader::sheet_names, 0))?;
    reader_cls.define_method("sheets_metadata", method!(NativeReader::sheets_metadata, 0))?;
    reader_cls.define_method("dimensions", method!(NativeReader::dimensions, 1))?;
    reader_cls.define_method("merged_regions", method!(NativeReader::merged_regions, 1))?;
    reader_cls.define_method("formulas", method!(NativeReader::formulas, 1))?;
    reader_cls.define_method("column_formats", method!(NativeReader::column_formats, 1))?;
    reader_cls.define_method("cell_formats", method!(NativeReader::cell_formats, 1))?;
    reader_cls.define_method("read_sheet", method!(NativeReader::read_sheet, 3))?;
    reader_cls.define_method("each_row", method!(NativeReader::each_row, 5))?;

    let writer_cls = module.define_class("NativeWriter", ruby.class_object())?;
    writer_cls.undef_default_alloc_func();
    writer_cls.define_singleton_method("new", function!(NativeWriter::new, 5))?;
    writer_cls.define_method("set_workbook_id", method!(NativeWriter::set_workbook_id, 1))?;
    writer_cls.define_method(
        "set_escape_formulas",
        method!(NativeWriter::set_escape_formulas, 1),
    )?;
    writer_cls.define_method(
        "set_large_integers",
        method!(NativeWriter::set_large_integers, 1),
    )?;
    writer_cls.define_method("set_on_truncate", method!(NativeWriter::set_on_truncate, 1))?;
    writer_cls.define_method("closed?", method!(NativeWriter::is_closed, 0))?;
    writer_cls.define_method("add_format", method!(NativeWriter::add_format, 1))?;
    writer_cls.define_method("add_sheet", method!(NativeWriter::add_sheet, 2))?;
    writer_cls.define_method("write_row", method!(NativeWriter::write_row, 5))?;
    writer_cls.define_method("write_rows", method!(NativeWriter::write_rows, 5))?;
    writer_cls.define_method("write_cell", method!(NativeWriter::write_cell, 5))?;
    writer_cls.define_method("sheet_row_count", method!(NativeWriter::sheet_row_count, 1))?;
    writer_cls.define_method("merge_range", method!(NativeWriter::merge_range, 7))?;
    writer_cls.define_method("autofilter", method!(NativeWriter::autofilter, 5))?;
    writer_cls.define_method(
        "set_column_width",
        method!(NativeWriter::set_column_width, 3),
    )?;
    writer_cls.define_method(
        "set_column_format",
        method!(NativeWriter::set_column_format, 3),
    )?;
    writer_cls.define_method("set_row_height", method!(NativeWriter::set_row_height, 3))?;
    writer_cls.define_method(
        "set_freeze_panes",
        method!(NativeWriter::set_freeze_panes, 3),
    )?;
    writer_cls.define_method("autofit", method!(NativeWriter::autofit, 1))?;
    writer_cls.define_method("autofit_cjk", method!(NativeWriter::autofit_cjk, 3))?;
    writer_cls.define_method(
        "set_sheet_hidden",
        method!(NativeWriter::set_sheet_hidden, 2),
    )?;
    writer_cls.define_method("insert_image", method!(NativeWriter::insert_image, 6))?;
    writer_cls.define_method("add_table", method!(NativeWriter::add_table, 6))?;
    writer_cls.define_method("insert_chart", method!(NativeWriter::insert_chart, 4))?;
    writer_cls.define_method(
        "add_conditional_format",
        method!(NativeWriter::add_conditional_format, 6),
    )?;
    writer_cls.define_method("set_tab_color", method!(NativeWriter::set_tab_color, 2))?;
    writer_cls.define_method(
        "set_screen_gridlines",
        method!(NativeWriter::set_screen_gridlines, 2),
    )?;
    writer_cls.define_method("protect", method!(NativeWriter::protect, 2))?;
    writer_cls.define_method("insert_note", method!(NativeWriter::insert_note, 7))?;
    writer_cls.define_method("add_dropdown", method!(NativeWriter::add_dropdown, 9))?;
    writer_cls.define_method("set_page_setup", method!(NativeWriter::set_page_setup, 2))?;
    writer_cls.define_method("save", method!(NativeWriter::save, 1))?;
    writer_cls.define_method("to_bytes", method!(NativeWriter::to_bytes, 0))?;

    let template_mod = module.define_module("NativeTemplate")?;
    template_mod.define_singleton_method(
        "render_bytes",
        function!(template::render_template_bytes, 6),
    )?;

    Ok(())
}
