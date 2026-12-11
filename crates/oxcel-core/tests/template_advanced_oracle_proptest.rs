#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    reason = "Integration test helpers and proptest harness"
)]

mod common;

use std::collections::HashMap;

use calamine::Data;
use common::{make_items_table, read_and_validate_ooxml_zip, XlsxBuilder};
use oxcel_core::reader::open_bytes_pure;
use oxcel_core::template::{render_template_pure, TemplateVal};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn multisheet_quoted_name_and_external_ref_matches_oracle(item_count in 0usize..=5) {
        let tpl = XlsxBuilder::new()
            .sheet(
                "Summary",
                r#"<dimension ref="A1:D1"/>
                <sheetData>
                  <row r="1">
                    <c r="A1"><f>SUM('Sales, 2026'!B2:B2)</f><v>0</v></c>
                    <c r="B1"><f>'Sales, 2026'!B2*2</f><v>0</v></c>
                    <c r="C1"><f>'Sales, 2026'!B3</f><v>0</v></c>
                    <c r="D1"><f>[1]'Sales, 2026'!B2</f><v>0</v></c>
                  </row>
                </sheetData>"#,
            )
            .sheet(
                "Sales, 2026",
                r#"<dimension ref="A1:B3"/>
                <sheetData>
                  <row r="1"><c r="A1" t="inlineStr"><is><t>Item</t></is></c><c r="B1" t="inlineStr"><is><t>Val</t></is></c></row>
                  <row r="2"><c r="A2" t="inlineStr"><is><t>{{items.name}}</t></is></c><c r="B2" t="inlineStr"><is><t>{{items.val}}</t></is></c></row>
                  <row r="3"><c r="A3" t="inlineStr"><is><t>Footer</t></is></c><c r="B3"><v>999</v></c></row>
                </sheetData>"#,
            )
            .build();

        let rendered = render_template_pure(tpl, &HashMap::new(), &make_items_table(item_count), false)
            .expect("multisheet render should succeed");
        let _parts = read_and_validate_ooxml_zip(&rendered);

        let mut wb = open_bytes_pure(rendered, Some("xlsx"), None).unwrap();
        let formulas = wb.worksheet_formula("Summary").unwrap();

        let expected_sum = if item_count == 0 {
            "SUM('Sales, 2026'!#REF!)".to_string()
        } else {
            format!("SUM('Sales, 2026'!B2:B{})", 1 + item_count)
        };
        let expected_single = if item_count == 0 {
            "'Sales, 2026'!#REF!*2".to_string()
        } else {
            "'Sales, 2026'!B2*2".to_string()
        };
        let expected_footer = format!("'Sales, 2026'!B{}", 2 + item_count);

        prop_assert_eq!(formulas.get_value((0, 0)).map(String::as_str), Some(expected_sum.as_str()));
        prop_assert_eq!(formulas.get_value((0, 1)).map(String::as_str), Some(expected_single.as_str()));
        prop_assert_eq!(formulas.get_value((0, 2)).map(String::as_str), Some(expected_footer.as_str()));
        prop_assert_eq!(formulas.get_value((0, 3)).map(String::as_str), Some("[1]'Sales, 2026'!B2"));
    }

    #[test]
    fn vertical_merge_spanning_table_shrink_and_degenerate_drop_matches_oracle(item_count in 0usize..=5) {
        let tpl = XlsxBuilder::new()
            .sheet(
                "M",
                r#"<dimension ref="A1:D3"/>
                <sheetData>
                  <row r="1"><c r="A1" t="inlineStr"><is><t>Sidebar</t></is></c><c r="B1" t="inlineStr"><is><t>Hdr</t></is></c></row>
                  <row r="2"><c r="B2" t="inlineStr"><is><t>{{items.name}}</t></is></c><c r="D2" t="inlineStr"><is><t>RightMerge</t></is></c></row>
                  <row r="3"><c r="B3" t="inlineStr"><is><t>Footer</t></is></c></row>
                </sheetData>
                <mergeCells count="2">
                  <mergeCell ref="A1:A3"/>
                  <mergeCell ref="D2:D3"/>
                </mergeCells>"#,
            )
            .build();

        let rendered = render_template_pure(tpl, &HashMap::new(), &make_items_table(item_count), false)
            .expect("vertical merge render should succeed");
        let _parts = read_and_validate_ooxml_zip(&rendered);

        let mut wb = open_bytes_pure(rendered, Some("xlsx"), None).unwrap();
        let mut merges: Vec<(u32, u32, u32, u32)> = wb
            .merged_regions_raw("M")
            .unwrap()
            .into_iter()
            .map(|d| (d.start.0, d.start.1, d.end.0, d.end.1))
            .collect();
        merges.sort_unstable();

        let last_row_0 = (1 + item_count) as u32;
        let expected = if item_count == 0 {
            vec![(0, 0, last_row_0, 0)]
        } else {
            vec![(0, 0, last_row_0, 0), (1, 3, last_row_0, 3)]
        };
        prop_assert_eq!(merges, expected);
    }

    #[test]
    fn full_ooxml_parts_and_shared_formula_match_oracle(item_count in 0usize..=4) {
        let tpl = XlsxBuilder::new()
            .default_content_type("vml", "application/vnd.openxmlformats-officedocument.vmlDrawing")
            .sheet(
                "Data",
                r#"<dimension ref="A1:C3"/>
                <sheetData>
                  <row r="1"><c r="A1" t="inlineStr"><is><t>Name</t></is></c><c r="B1" t="inlineStr"><is><t>Val</t></is></c><c r="C1" t="inlineStr"><is><t>Calc</t></is></c></row>
                  <row r="2"><c r="A2" t="inlineStr"><is><t>{{items.name}}</t></is></c><c r="B2" t="inlineStr"><is><t>{{items.val}}</t></is></c><c r="C2"><f t="shared" ref="C2:C2" si="0">B2*10</f><v>0</v></c></row>
                  <row r="3"><c r="A3" t="inlineStr"><is><t>Footer</t></is></c><c r="B3"><v>1</v></c><c r="C3"><f t="shared" si="0"/></c></row>
                </sheetData>
                <autoFilter ref="A1:C2"/>
                <conditionalFormatting sqref="B2:B2"><cfRule type="cellIs" operator="greaterThan" priority="1"><formula>0</formula></cfRule></conditionalFormatting>
                <dataValidations count="1"><dataValidation type="whole" sqref="B2:B5"><formula1>0</formula1></dataValidation></dataValidations>
                <drawing r:id="rId4"/>
                <legacyDrawing r:id="rId3"/>
                <tableParts count="1"><tablePart r:id="rId1"/></tableParts>"#,
            )
            .part(
                "xl/worksheets/_rels/sheet1.xml.rels",
                None,
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
                <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/>
                  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="../comments1.xml"/>
                  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing" Target="../drawings/vmlDrawing1.vml"/>
                  <Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>
                </Relationships>"#,
            )
            .part(
                "xl/tables/table1.xml",
                Some("application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml"),
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
                <table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="T1" displayName="T1" ref="A1:C2" headerRowCount="1">
                  <autoFilter ref="A1:C2"/>
                  <tableColumns count="3"><tableColumn id="1" name="Name"/><tableColumn id="2" name="Val"/><tableColumn id="3" name="Calc"/></tableColumns>
                </table>"#,
            )
            .part(
                "xl/comments1.xml",
                Some("application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml"),
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
                <comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
                  <commentList><comment ref="A3" authorId="0"><text><t>FootNote</t></text></comment></commentList>
                </comments>"#,
            )
            .part(
                "xl/drawings/vmlDrawing1.vml",
                None,
                r#"<xml xmlns:x="urn:schemas-microsoft-com:office:excel"><v:shape><x:ClientData><x:Anchor>0, 0, 2, 0, 2, 0, 3, 0</x:Anchor><x:Row>2</x:Row></x:ClientData></v:shape></xml>"#,
            )
            .part(
                "xl/drawings/drawing1.xml",
                Some("application/vnd.openxmlformats-officedocument.drawing+xml"),
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
                <xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing">
                  <xdr:twoCellAnchor><xdr:from><xdr:col>0</xdr:col><xdr:row>2</xdr:row></xdr:from><xdr:to><xdr:col>3</xdr:col><xdr:row>4</xdr:row></xdr:to></xdr:twoCellAnchor>
                </xdr:wsDr>"#,
            )
            .part(
                "xl/drawings/_rels/drawing1.xml.rels",
                None,
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
                <Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/>
                </Relationships>"#,
            )
            .part(
                "xl/charts/chart1.xml",
                Some("application/vnd.openxmlformats-officedocument.drawingml.chart+xml"),
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
                <c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
                  <c:f>Data!$B$2:$B$2</c:f>
                </c:chartSpace>"#,
            )
            .build();

        let rendered = render_template_pure(tpl, &HashMap::new(), &make_items_table(item_count), false)
            .expect("full OOXML parts render should succeed");
        let xmls = read_and_validate_ooxml_zip(&rendered);

        let out_sheet = &xmls["xl/worksheets/sheet1.xml"];
        let out_comments = &xmls["xl/comments1.xml"];
        let out_vml = &xmls["xl/drawings/vmlDrawing1.vml"];
        let out_drawing = &xmls["xl/drawings/drawing1.xml"];
        let out_chart = &xmls["xl/charts/chart1.xml"];

        let footer_row_1 = 2 + item_count;
        let footer_row_0 = 1 + item_count;
        let expected_comment_ref = format!(r#"ref="A{footer_row_1}""#);
        let expected_vml_row = format!("<x:Row>{footer_row_0}</x:Row>");
        let expected_drawing_row = format!("<xdr:row>{footer_row_0}</xdr:row>");
        prop_assert!(out_comments.contains(&expected_comment_ref));
        prop_assert!(out_vml.contains(&expected_vml_row));
        prop_assert!(out_drawing.contains(&expected_drawing_row));

        if item_count == 0 {
            prop_assert!(!out_sheet.contains("<tablePart"));
            prop_assert!(out_chart.contains("#REF!"));
        } else {
            let last_data = 1 + item_count;
            let out_table = &xmls["xl/tables/table1.xml"];
            let expected_table_ref = format!(r#"ref="A1:C{last_data}""#);
            let expected_af_ref = format!(r#"autoFilter ref="A1:C{last_data}""#);
            let expected_cf_ref = format!(r#"sqref="B2:B{last_data}""#);
            let expected_chart_ref = format!("<c:f>Data!$B$2:$B${last_data}</c:f>");
            prop_assert!(out_table.contains(&expected_table_ref));
            prop_assert!(out_sheet.contains(&expected_af_ref));
            prop_assert!(out_sheet.contains(&expected_cf_ref));
            prop_assert!(out_chart.contains(&expected_chart_ref));

            let mut wb = open_bytes_pure(rendered, Some("xlsx"), None).unwrap();
            let formulas = wb.worksheet_formula("Data").unwrap();
            for i in 0..item_count {
                let expected = format!("B{}*10", 2 + i);
                prop_assert_eq!(formulas.get_value(((1 + i) as u32, 2)).map(String::as_str), Some(expected.as_str()));
            }
            let expected_footer = format!("B{footer_row_1}*10");
            prop_assert_eq!(
                formulas.get_value((footer_row_0 as u32, 2)).map(String::as_str),
                Some(expected_footer.as_str())
            );
        }
    }

    #[test]
    fn shared_strings_and_inline_str_templates_render_identically(
        item_count in 0usize..=5,
        title in "[A-Za-z0-9 日本語&<>]{1,12}",
    ) {
        let tpl_inline = XlsxBuilder::new()
            .sheet(
                "S",
                r#"<dimension ref="A1:B3"/>
                <sheetData>
                  <row r="1"><c r="A1" t="inlineStr"><is><t>Title: {{title}}</t></is></c></row>
                  <row r="2"><c r="A2" t="inlineStr"><is><t>{{items.name}}</t></is></c><c r="B2" t="inlineStr"><is><t>{{items.val}}</t></is></c></row>
                  <row r="3"><c r="A3" t="inlineStr"><is><t>Total</t></is></c><c r="B3"><f>SUM(B2:B2)</f><v>0</v></c></row>
                </sheetData>"#,
            )
            .build();

        let tpl_shared = XlsxBuilder::new()
            .shared_strings(&["Title: {{title}}", "{{items.name}}", "{{items.val}}", "Total"])
            .sheet(
                "S",
                r#"<dimension ref="A1:B3"/>
                <sheetData>
                  <row r="1"><c r="A1" t="s"><v>0</v></c></row>
                  <row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2" t="s"><v>2</v></c></row>
                  <row r="3"><c r="A3" t="s"><v>3</v></c><c r="B3"><f>SUM(B2:B2)</f><v>0</v></c></row>
                </sheetData>"#,
            )
            .build();

        let scalars = HashMap::from([("title".to_string(), TemplateVal::Str(title))]);
        let tables = make_items_table(item_count);

        let out_inline = render_template_pure(tpl_inline, &scalars, &tables, false).unwrap();
        let out_shared = render_template_pure(tpl_shared, &scalars, &tables, false).unwrap();

        let _ = read_and_validate_ooxml_zip(&out_inline);
        let _ = read_and_validate_ooxml_zip(&out_shared);

        let mut wb_inline = open_bytes_pure(out_inline, Some("xlsx"), None).unwrap();
        let mut wb_shared = open_bytes_pure(out_shared, Some("xlsx"), None).unwrap();

        let rows_inline: Vec<Vec<Data>> = wb_inline.worksheet_range("S").unwrap().rows().map(<[Data]>::to_vec).collect();
        let rows_shared: Vec<Vec<Data>> = wb_shared.worksheet_range("S").unwrap().rows().map(<[Data]>::to_vec).collect();
        let forms_inline: Vec<Vec<String>> = wb_inline.worksheet_formula("S").unwrap().rows().map(<[String]>::to_vec).collect();
        let forms_shared: Vec<Vec<String>> = wb_shared.worksheet_formula("S").unwrap().rows().map(<[String]>::to_vec).collect();

        prop_assert_eq!(rows_inline, rows_shared);
        prop_assert_eq!(forms_inline, forms_shared);
    }
}
