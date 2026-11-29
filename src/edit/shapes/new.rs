//! New shapes: a text box and a simple table, written as PowerPoint writes
//! them (the corpus decks' text boxes and `objects.pptx`'s table).

use chimaera_plugin_api::serde_json::Value;

use chimaera_plugin_api::serde_json::json;

use super::format::{self, colour_arg, Colour, Fmt};
use super::text::{paras_arg, NewPara};
use super::{name_arg, ns_prefix, parse, prefix, splice, tree_end, Cx, Done, Fail, Splice};
use crate::edit::{box_arg, esc, esc_attr, free_shape_id, sp_tree, Made, ShapeRef, NS_A, NS_P};
use crate::pptx::Rect;
use crate::timing;

const COLOR_SAID: &str =
    "color: a theme colour (text1, accent1 to accent6, …) or six hex digits, like \"1F4E79\"";

/// Table bounds.
pub const ROWS_MAX: usize = 50;
pub const COLS_MAX: usize = 20;
pub const CELL_MAX: usize = 2_000;

/// PowerPoint's default table style (Medium Style 2 - Accent 1): built in,
/// so no entry in `ppt/tableStyles.xml` is needed. As `objects.pptx`, saved
/// by PowerPoint, writes it.
pub const TABLE_STYLE: &str = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";

const TABLE_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/table";
const NS_A16: &str = "http://schemas.microsoft.com/office/drawing/2014/main";

/// The slide, its XML, the tree's end and the new shape's id and prefixes.
struct Slot {
    part: String,
    xml: String,
    at: usize,
    id: u32,
    p: String,
    a: String,
    a_decl: String,
}

fn slot(cx: &Cx, slide: u32) -> Result<Slot, Fail> {
    let (at, xml) = cx.slide_xml(slide)?;
    let id = free_shape_id(&at.part, &xml).map_err(Fail::Bad)?;
    let (end, p, a, a_decl) = {
        let doc = parse(&at.part, &xml)?;
        let tree =
            sp_tree(&doc).ok_or_else(|| Fail::Bad(format!("slide {slide} has no shape tree")))?;
        let (a, decl) = ns_prefix(tree, NS_A, "a");
        (tree_end(&xml, tree)?, prefix(tree, NS_P), a, decl)
    };
    Ok(Slot {
        part: at.part,
        xml,
        at: end,
        id,
        p,
        a,
        a_decl,
    })
}

fn put(cx: &mut Cx, s: &Slot, el: String) -> Result<(), Fail> {
    let new = splice(&s.xml, vec![Splice::insert(s.at, el)])?;
    cx.pkg.set(&s.part, new.into_bytes()).map_err(Fail::Bad)
}

fn xfrm(el: &str, a: &str, r: &Rect) -> String {
    format!(
        "<{el}><{a}off x=\"{}\" y=\"{}\"/><{a}ext cx=\"{}\" cy=\"{}\"/></{el}>",
        r.x, r.y, r.w, r.h
    )
}

fn box_words(r: &Rect) -> String {
    super::box_words(r.x, r.y, r.w, r.h)
}

// ---- add_text ----

/// `add_text {slide, box, text, name?, size?, bold?, italic?, color?, align?}`.
pub fn add_text(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let slide = cx.slide_arg(a, "slide")?;
    let rect = box_arg(a, "box")?;
    let paras = paras_arg(a, "text")?;
    let name = name_arg(a, "name")?;
    let size = match &a["size"] {
        Value::Null => None,
        v => Some(
            v.as_f64()
                .filter(|s| s.is_finite() && (1.0..=400.0).contains(s))
                .ok_or_else(|| Fail::Bad("size: give points, 1 to 400".into()))?,
        ),
    };
    let flag = |k: &str| -> Result<bool, Fail> {
        match &a[k] {
            Value::Null => Ok(false),
            Value::Bool(b) => Ok(*b),
            _ => Err(Fail::Bad(format!("{k}: true or false"))),
        }
    };
    let (bold, italic) = (flag("bold")?, flag("italic")?);
    let color = match &a["color"] {
        Value::Null => None,
        Value::String(c) => Some(match colour_arg(c) {
            Some(Colour::Rgb(h)) => format!("<{{a}}srgbClr val=\"{h}\"/>"),
            Some(Colour::Scheme(v)) => format!("<{{a}}schemeClr val=\"{v}\"/>"),
            None => return Err(Fail::Bad(COLOR_SAID.into())),
        }),
        _ => return Err(Fail::Bad(COLOR_SAID.into())),
    };
    // Shape-wide bullets and underline are each paragraph's unless it
    // says its own.
    let wide = Fmt {
        bullets: Fmt::of(&json!({"bullets": a["bullets"]}), "add_text")?.bullets,
        underline: Fmt::of(&json!({"underline": a["underline"]}), "add_text")?.underline,
        ..Fmt::default()
    };
    let align = match a["align"].as_str() {
        None if a["align"].is_null() => None,
        Some("left") => Some("l"),
        Some("center") => Some("ctr"),
        Some("right") => Some("r"),
        Some("justify") => Some("just"),
        _ => {
            return Err(Fail::Bad(
                "align: \"left\", \"center\", \"right\" or \"justify\"".into(),
            ))
        }
    };
    let s = slot(cx, slide)?;
    let name = name.unwrap_or_else(|| format!("TextBox {}", s.id.saturating_sub(1)));
    let (p, an) = (&s.p, &s.a);
    // Run properties, in the schema's attribute order (sz, b, i), the
    // colour as their only child.
    let mut attrs = String::new();
    if let Some(sz) = size {
        attrs.push_str(&format!(" sz=\"{}\"", (sz * 100.0).round() as i64));
    }
    if bold {
        attrs.push_str(" b=\"1\"");
    }
    if italic {
        attrs.push_str(" i=\"1\"");
    }
    let props = |el: &str| match &color {
        Some(c) => format!(
            "<{an}{el}{attrs}><{an}solidFill>{}</{an}solidFill></{an}{el}>",
            c.replace("{a}", an)
        ),
        None if attrs.is_empty() && el == "rPr" => String::new(),
        None => format!("<{an}{el}{attrs}/>"),
    };
    let body: String = paras
        .iter()
        .map(|para: &NewPara| {
            let mut pp = String::new();
            if let Some(l) = para.level.filter(|l| *l > 0) {
                pp.push_str(&format!(" lvl=\"{l}\""));
            }
            if let Some(al) = align {
                pp.push_str(&format!(" algn=\"{al}\""));
            }
            let ppr = if pp.is_empty() {
                String::new()
            } else {
                format!("<{an}pPr{pp}/>")
            };
            if para.text.is_empty() {
                format!("<{an}p>{ppr}{}</{an}p>", props("endParaRPr"))
            } else {
                format!(
                    "<{an}p>{ppr}<{an}r>{}<{an}t>{}</{an}t></{an}r></{an}p>",
                    props("rPr"),
                    esc(&para.text)
                )
            }
        })
        .collect();
    let el = format!(
        "<{p}sp{decl}><{p}nvSpPr><{p}cNvPr id=\"{id}\" name=\"{name}\"/><{p}cNvSpPr txBox=\"1\"/><{p}nvPr/></{p}nvSpPr><{p}spPr>{xf}<{an}prstGeom prst=\"rect\"><{an}avLst/></{an}prstGeom><{an}noFill/></{p}spPr><{p}txBody><{an}bodyPr wrap=\"square\"><{an}spAutoFit/></{an}bodyPr><{an}lstStyle/>{body}</{p}txBody></{p}sp>",
        decl = s.a_decl,
        id = s.id,
        name = esc_attr(&name),
        xf = xfrm(&format!("{an}xfrm"), an, &rect),
    );
    put(cx, &s, el)?;
    let mut line = format!(
        "slide {slide} #{} {} added: text box at {}, {} paragraph{}",
        s.id,
        timing::label(&name),
        box_words(&rect),
        paras.len(),
        if paras.len() == 1 { "" } else { "s" }
    );
    // Each paragraph's own formatting (over the box's), on what was written.
    let which: Vec<(usize, Fmt)> = paras
        .iter()
        .enumerate()
        .map(|(i, p)| (i, p.fmt.or(&wide)))
        .filter(|(_, f)| !f.is_empty())
        .collect();
    if !which.is_empty() {
        let r = ShapeRef {
            slide,
            id: s.id,
            name: None,
            cid: None,
        };
        format::apply(cx, &r, None, &which, None)?;
        let picked: Vec<usize> = which.iter().map(|(i, _)| *i).collect();
        if let Some(w) = format::now_words(cx, &r, &picked) {
            line.push_str(&format!("; {w}"));
        }
    }
    Ok(Done {
        line,
        made: Some(Made::Shape { slide, id: s.id }),
        ..Done::default()
    })
}

// ---- add_table ----

/// A cell's text: a string, a number, or null (empty).
fn cell_text(v: &Value, r: usize, c: usize) -> Result<String, Fail> {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        _ => return Err(Fail::Bad(format!("rows: cell {r},{c} is not text"))),
    };
    if s.chars().count() > CELL_MAX {
        return Err(Fail::Bad(format!(
            "rows: cell {r},{c} is over {CELL_MAX} characters"
        )));
    }
    Ok(s)
}

/// `n` parts of `total` that sum to it exactly (the first ones a unit
/// larger when it does not divide).
fn shares(total: i64, n: usize) -> Vec<i64> {
    let n64 = n.max(1) as i64;
    let (q, r) = (total / n64, total % n64);
    (0..n64).map(|i| q + i64::from(i < r)).collect()
}

/// `add_table {slide, box, rows, header?, name?}`.
pub fn add_table(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let slide = cx.slide_arg(a, "slide")?;
    let rect = box_arg(a, "box")?;
    let name = name_arg(a, "name")?;
    let header = match &a["header"] {
        Value::Null => true,
        Value::Bool(b) => *b,
        _ => return Err(Fail::Bad("header: true or false".into())),
    };
    let rows_in = a["rows"].as_array().ok_or_else(|| {
        Fail::Bad("give `rows`: a list of rows, each a list of cell texts".into())
    })?;
    if rows_in.is_empty() || rows_in.len() > ROWS_MAX {
        return Err(Fail::Bad(format!("rows: 1 to {ROWS_MAX} rows")));
    }
    let mut rows: Vec<Vec<String>> = Vec::with_capacity(rows_in.len());
    for (i, row) in rows_in.iter().enumerate() {
        let cells = row
            .as_array()
            .ok_or_else(|| Fail::Bad(format!("rows: row {} is not a list of cell texts", i + 1)))?;
        if cells.len() > COLS_MAX {
            return Err(Fail::Bad(format!(
                "rows: row {} has {} cells; at most {COLS_MAX} columns",
                i + 1,
                cells.len()
            )));
        }
        rows.push(
            cells
                .iter()
                .enumerate()
                .map(|(j, c)| cell_text(c, i + 1, j + 1))
                .collect::<Result<_, _>>()?,
        );
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 {
        return Err(Fail::Bad("rows: give at least one cell".into()));
    }
    let widths = shares(rect.w, cols);
    let heights = shares(rect.h, rows.len());
    if widths.iter().chain(&heights).any(|v| *v <= 0) {
        return Err(Fail::Bad(
            "box: too small for that many rows and columns".into(),
        ));
    }
    let s = slot(cx, slide)?;
    let name = name.unwrap_or_else(|| format!("Table {}", s.id.saturating_sub(1)));
    let (p, an) = (&s.p, &s.a);
    let ext = |uri: &str, el: &str, val: usize| {
        format!(
            "<{an}extLst><{an}ext uri=\"{uri}\"><a16:{el} xmlns:a16=\"{NS_A16}\" val=\"{val}\"/></{an}ext></{an}extLst>"
        )
    };
    let grid: String = widths
        .iter()
        .enumerate()
        .map(|(i, w)| {
            format!(
                "<{an}gridCol w=\"{w}\">{}</{an}gridCol>",
                ext("{9D8B030D-6E8A-4147-A177-3AD203B41FA5}", "colId", 20000 + i)
            )
        })
        .collect();
    let mut trs = String::new();
    for (i, (row, h)) in rows.iter().zip(&heights).enumerate() {
        trs.push_str(&format!("<{an}tr h=\"{h}\">"));
        for c in 0..cols {
            let text = row.get(c).map_or("", String::as_str);
            let ps: String = text
                .split('\n')
                .map(|line| {
                    let line = line.strip_suffix('\r').unwrap_or(line);
                    if line.is_empty() {
                        format!("<{an}p><{an}endParaRPr/></{an}p>")
                    } else {
                        format!("<{an}p><{an}r><{an}t>{}</{an}t></{an}r></{an}p>", esc(line))
                    }
                })
                .collect();
            trs.push_str(&format!(
                "<{an}tc><{an}txBody><{an}bodyPr/><{an}lstStyle/>{ps}</{an}txBody><{an}tcPr/></{an}tc>"
            ));
        }
        trs.push_str(&ext(
            "{0D108BD9-81ED-4DB2-BD59-A6C34878D82A}",
            "rowId",
            10000 + i,
        ));
        trs.push_str(&format!("</{an}tr>"));
    }
    let tbl_pr = if header {
        format!("<{an}tblPr firstRow=\"1\" bandRow=\"1\">")
    } else {
        format!("<{an}tblPr bandRow=\"1\">")
    };
    let el = format!(
        "<{p}graphicFrame{decl}><{p}nvGraphicFramePr><{p}cNvPr id=\"{id}\" name=\"{name}\"/><{p}cNvGraphicFramePr><{an}graphicFrameLocks noGrp=\"1\"/></{p}cNvGraphicFramePr><{p}nvPr/></{p}nvGraphicFramePr>{xf}<{an}graphic><{an}graphicData uri=\"{TABLE_URI}\"><{an}tbl>{tbl_pr}<{an}tableStyleId>{TABLE_STYLE}</{an}tableStyleId></{an}tblPr><{an}tblGrid>{grid}</{an}tblGrid>{trs}</{an}tbl></{an}graphicData></{an}graphic></{p}graphicFrame>",
        decl = s.a_decl,
        id = s.id,
        name = esc_attr(&name),
        xf = xfrm(&format!("{p}xfrm"), an, &rect),
    );
    put(cx, &s, el)?;
    Ok(Done {
        line: format!(
            "slide {slide} #{} {} added: table, {} row{} × {cols} column{} at {}{}",
            s.id,
            timing::label(&name),
            rows.len(),
            if rows.len() == 1 { "" } else { "s" },
            if cols == 1 { "" } else { "s" },
            box_words(&rect),
            if header { ", header row" } else { "" }
        ),
        made: Some(Made::Shape { slide, id: s.id }),
        ..Done::default()
    })
}
