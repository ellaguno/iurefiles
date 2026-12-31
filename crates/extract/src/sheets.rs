//! Una hoja de cálculo como cuadrícula: lo que se vería en Excel, con sus formatos de número, fechas,
//! rellenos y anchos. De un CSV, lo mismo con lo poco que trae.

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::ooxml::{MAX_NODES, Node, Package, Rgb, Theme, hex, luminance};
use crate::view::{Cell, Sheet, cell};
use crate::{ExtractError, office, plain};

pub const MAX_ROWS: usize = 2_000;
const MAX_COLS: usize = 200;
const MAX_CELLS: usize = 80_000;
const MAX_SHEETS: usize = 60;
/// Letras de una celda que se muestran.
const MAX_CELL: usize = 500;
/// Textos compartidos que se guardan, en bytes.
const MAX_STRINGS: usize = 64 * 1024 * 1024;

#[derive(Default)]
struct Look {
    code: String,
    bold: bool,
    fill: Option<Rgb>,
    align: Option<u8>,
}

pub fn xlsx(pack: &mut Package, only_first: bool) -> Result<Vec<Sheet>, ExtractError> {
    let main =
        pack.part("xl/workbook.xml").ok_or_else(|| ExtractError::Other("no contiene un libro de Excel".into()))?;
    let (book, _) = pack.tree(&main, MAX_NODES)?;
    let rels = pack.rels(&main);
    let theme = Theme::new(&pack.maybe("xl/theme/theme1.xml"));
    let looks = looks(&pack.maybe("xl/styles.xml"), &theme);
    let strings = strings(pack);
    let old = book.kid("workbookPr").and_then(|p| p.attr("date1904")).is_some_and(|v| v == "1" || v == "true");
    let listed: Vec<&Node> = book.kid("sheets").map(|s| s.all("sheet").collect()).unwrap_or_default();
    let seen = listed.iter().filter(|s| s.attr("state").is_none_or(|s| s == "visible"));
    let mut left = MAX_CELLS;
    let mut out = Vec::new();
    for s in seen.take(if only_first { 1 } else { MAX_SHEETS }) {
        let name = s.attr("name").unwrap_or_default().to_string();
        let sheet = match s.attr("r:id").and_then(|id| rels.get(id)) {
            // Las hojas de gráfica no traen celdas.
            Some(part) if part.contains("worksheets") => {
                let (n, cut) = pack.tree(part, MAX_NODES)?;
                let mut sh = sheet(&n, &strings, &looks, old, &mut left);
                sh.cut |= cut;
                sh
            }
            _ => Sheet::default(),
        };
        out.push(Sheet { name, ..sheet });
    }
    if out.is_empty() { Err(ExtractError::Other("el libro no tiene hojas".into())) } else { Ok(out) }
}

/// Los textos compartidos, sin construir su árbol: pueden ser cientos de miles.
fn strings(pack: &mut Package) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Some(part) = pack.part("xl/sharedStrings.xml") else { return out };
    let Ok(src) = office::entry(&mut pack.zip, &part) else { return out };
    let mut xml = Reader::from_reader(src);
    xml.config_mut().check_end_names = false;
    let (mut buf, mut total) = (Vec::new(), 0usize);
    let (mut text, mut guide) = (false, false);
    while let Ok(ev) = xml.read_event_into(&mut buf) {
        let mut add = |t: &str| {
            if let Some(s) = out.last_mut().filter(|s| text && !guide && s.len() < MAX_CELL * 4) {
                s.push_str(t);
                total += t.len();
            }
        };
        match ev {
            Event::Eof => break,
            Event::Text(t) => add(&t),
            Event::CData(t) => add(&t),
            Event::GeneralRef(r) => {
                if let Some(c) = plain::entity(&r) {
                    add(c.encode_utf8(&mut [0; 4]));
                }
            }
            Event::Start(e) => match e.local_name().as_ref() {
                "si" => out.push(String::new()),
                "t" => text = true,
                "rPh" => guide = true,
                _ => {}
            },
            Event::Empty(e) if e.local_name().as_ref() == "si" => out.push(String::new()),
            Event::End(e) => match e.local_name().as_ref() {
                "t" => text = false,
                "rPh" => guide = false,
                _ => {}
            },
            _ => {}
        }
        if total > MAX_STRINGS {
            break;
        }
        buf.clear();
    }
    out
}

fn looks(n: &Node, theme: &Theme) -> Vec<Look> {
    let list = |name: &str, kid: &'static str| -> Vec<&Node> {
        n.kid(name).map(|l| l.kids.iter().filter(|k| k.name == kid).collect()).unwrap_or_default()
    };
    let (fonts, fills) = (list("fonts", "font"), list("fills", "fill"));
    let codes: std::collections::HashMap<u32, String> = list("numFmts", "numFmt")
        .iter()
        .filter_map(|f| Some((f.attr("numFmtId")?.parse().ok()?, f.attr("formatCode")?.to_string())))
        .collect();
    let of = |x: &&Node| {
        let index = |a: &str| x.attr(a).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        let id = index("numFmtId") as u32;
        let fill = fills.get(index("fillId")).and_then(|f| f.kid("patternFill"));
        let fill = fill.filter(|p| p.attr("patternType") == Some("solid")).and_then(|p| p.kid("fgColor"));
        Look {
            code: codes.get(&id).cloned().unwrap_or_else(|| built_in(id).into()),
            bold: fonts.get(index("fontId")).and_then(|f| f.kid("b")).is_some_and(Node::on),
            fill: fill.and_then(|c| color(c, theme)).filter(|c| *c != [255; 3]),
            align: x.kid("alignment").and_then(|a| match a.attr("horizontal")? {
                "center" | "centerContinuous" => Some(cell::CENTER),
                "right" => Some(cell::RIGHT),
                "left" => Some(0),
                _ => None,
            }),
        }
    };
    list("cellXfs", "xf").iter().map(of).collect()
}

fn color(n: &Node, theme: &Theme) -> Option<Rgb> {
    let base = match (n.attr("rgb"), n.attr("theme").and_then(|t| t.parse().ok())) {
        (Some(h), _) => hex(h)?,
        (None, Some(i)) => theme.index(i),
        // Los de la paleta vieja: solo los usuales.
        _ => match n.attr("indexed")? {
            "9" => [255; 3],
            "10" => [255, 0, 0],
            "13" => [255, 255, 0],
            "22" => [192; 3],
            "23" => [128; 3],
            "43" => [255, 255, 153],
            "44" => [153, 204, 255],
            _ => return None,
        },
    };
    let t = n.num("tint").unwrap_or(0.0).clamp(-1.0, 1.0);
    Some(if t < 0.0 { luminance(base, 1.0 + t, 0.0) } else { luminance(base, 1.0 - t, t) })
}

fn built_in(id: u32) -> &'static str {
    match id {
        1 => "0",
        2 => "0.00",
        3 | 37 | 38 => "#,##0",
        4 | 39 | 40 | 43 => "#,##0.00",
        5..=6 | 42 => "$#,##0",
        7..=8 | 44 => "$#,##0.00",
        9 => "0%",
        10 => "0.00%",
        14..=17 | 27..=31 | 36 | 50..=58 => "yyyy-mm-dd",
        18..=20 | 45..=47 => "hh:mm",
        21 => "hh:mm:ss",
        22 => "yyyy-mm-dd hh:mm",
        _ => "",
    }
}

/// `BC12` → columna 54, renglón 11.
fn place(r: &str) -> Option<(usize, usize)> {
    let split = r.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = r.split_at_checked(split)?;
    let mut col = 0usize;
    for b in letters.bytes() {
        col = col.checked_mul(26)?.checked_add(usize::from(b.to_ascii_uppercase().checked_sub(b'A')?) + 1)?;
    }
    Some((col.checked_sub(1)?, digits.parse::<usize>().ok()?.checked_sub(1)?))
}

fn sheet(n: &Node, strings: &[String], looks: &[Look], old: bool, left: &mut usize) -> Sheet {
    let mut out = Sheet::default();
    let mut next = 0;
    for row in n.kid("sheetData").iter().flat_map(|d| d.all("row")) {
        let at = row.attr("r").and_then(|r| r.parse::<usize>().ok()).and_then(|r| r.checked_sub(1)).unwrap_or(next);
        if at >= MAX_ROWS || *left == 0 {
            out.cut = true;
            break;
        }
        next = at + 1;
        let mut cells: Vec<Cell> = Vec::new();
        for c in row.all("c") {
            let col = c.attr("r").and_then(place).map_or(cells.len(), |p| p.0);
            if col >= MAX_COLS || *left == 0 {
                out.cut = true;
                break;
            }
            let look = c.attr("s").and_then(|s| s.parse::<usize>().ok()).and_then(|s| looks.get(s));
            let v = c.kid("v").map(|v| v.text.as_str()).unwrap_or_default();
            let (text, number) = match c.attr("t").unwrap_or("n") {
                "s" => {
                    (v.trim().parse::<usize>().ok().and_then(|i| strings.get(i)).cloned().unwrap_or_default(), false)
                }
                "inlineStr" => (c.kid("is").map(inline).unwrap_or_default(), false),
                "b" => (if v == "1" { "TRUE".into() } else { "FALSE".into() }, false),
                "n" => match v.trim().parse::<f64>() {
                    Ok(n) => (number(n, look.map_or("", |l| &l.code), old), true),
                    Err(_) => (v.to_string(), false),
                },
                _ => (v.to_string(), false),
            };
            let fill = look.and_then(|l| l.fill);
            if text.is_empty() && fill.is_none() {
                continue;
            }
            // Una celda muy a la derecha cuesta lo que las vacías que la preceden.
            *left = left.saturating_sub((col + 1).saturating_sub(cells.len()).max(1));
            if cells.len() <= col {
                cells.resize(col + 1, Cell::default());
            }
            // Una de texto largo cuesta como varias.
            *left = left.saturating_sub(text.len().min(MAX_CELL * 4) / 40);
            let align = look.and_then(|l| l.align).unwrap_or(if number { cell::RIGHT } else { 0 });
            let style = align | if look.is_some_and(|l| l.bold) { cell::BOLD } else { 0 };
            if let Some(slot) = cells.get_mut(col) {
                *slot = Cell { text: text.chars().take(MAX_CELL).collect(), style, fill };
            }
        }
        out.rows.resize(at, Vec::new());
        out.rows.push(cells);
    }
    while out.rows.last().is_some_and(Vec::is_empty) {
        out.rows.pop();
    }
    let cols = out.rows.iter().map(Vec::len).max().unwrap_or(0);
    out.widths = guess_widths(&out.rows, cols);
    for c in n.kid("cols").iter().flat_map(|c| c.all("col")) {
        let (Some(a), Some(b), Some(w)) = (c.num("min"), c.num("max"), c.num("width")) else { continue };
        let hidden = matches!(c.attr("hidden"), Some("1" | "true"));
        let (a, b) = ((a.max(1.0) as usize - 1).min(cols), (b.max(0.0) as usize).min(cols));
        for slot in out.widths.get_mut(a..b.max(a)).into_iter().flatten() {
            *slot = if hidden { 0.0 } else { w.clamp(1.0, 80.0) };
        }
    }
    out
}

fn inline(n: &Node) -> String {
    n.kids.iter().map(|k| if k.name == "t" { k.text.clone() } else { inline(k) }).collect()
}

/// En letras, como los de Excel.
fn guess_widths(rows: &[Vec<Cell>], cols: usize) -> Vec<f32> {
    let mut w = vec![0usize; cols];
    for r in rows.iter().take(300) {
        for (w, c) in w.iter_mut().zip(r) {
            *w = (*w).max(c.text.lines().next().unwrap_or_default().chars().count());
        }
    }
    w.into_iter().map(|w| (w as f32 + 2.0).clamp(8.0, 42.0)).collect()
}

/// Un número con su formato de Excel. Las fechas salen siempre como `2026-12-31`.
fn number(v: f64, code: &str, old: bool) -> String {
    let mut plain = String::new();
    let mut literal = String::new();
    let mut it = code.chars();
    // Solo el formato de los positivos; el signo se agrega aparte.
    while let Some(c) = it.next() {
        match c {
            ';' => break,
            '"' => literal.extend(it.by_ref().take_while(|c| *c != '"')),
            '\\' => literal.extend(it.next()),
            '_' | '*' => {
                it.next();
            }
            '[' => {
                let inside: String = it.by_ref().take_while(|c| *c != ']').collect();
                if let Some(m) = inside.strip_prefix('$') {
                    literal.push_str(m.split('-').next().unwrap_or_default());
                } else if inside.starts_with(['h', 'm', 's', 'H', 'M', 'S']) {
                    plain.push_str(&inside);
                }
            }
            c => plain.push(c),
        }
    }
    let low = plain.to_lowercase();
    if low.is_empty() || low == "general" || low == "@" {
        return format!("{}{}", general(v), if low.is_empty() { "" } else { literal.trim_end() });
    }
    if low.contains(['y', 'd', 'h', 's']) || low.contains('m') && !low.contains(['0', '#']) {
        return date(v, &low, old);
    }
    let digits = plain.split('.').nth(1).map_or(0, |d| d.chars().take_while(|c| matches!(c, '0' | '#' | '?')).count());
    let percent = plain.contains('%');
    let value = if percent { v * 100.0 } else { v };
    let mut s = format!("{:.*}", digits.min(10), value.abs());
    if plain.contains(',') {
        s = thousands(&s);
    }
    let zero = s.chars().all(|c| matches!(c, '0' | '.' | ','));
    let money = if plain.contains('$') { "$" } else { "" };
    let (before, after) = match literal.trim() {
        "" => (money.to_string(), String::new()),
        // Un símbolo de moneda va delante; una unidad, detrás.
        l if l.chars().all(|c| !c.is_alphanumeric()) => (l.to_string(), String::new()),
        l => (money.to_string(), format!(" {l}")),
    };
    format!("{}{before}{s}{}{after}", if v < 0.0 && !zero { "-" } else { "" }, if percent { "%" } else { "" })
}

fn general(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 {
        return format!("{v:.0}");
    }
    if v.abs() >= 1e15 || v.abs() < 1e-6 {
        return format!("{v:e}");
    }
    let s = format!("{v:.9}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn thousands(s: &str) -> String {
    let (int, dec) = s.split_once('.').map_or((s, None), |(a, b)| (a, Some(b)));
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    dec.map_or(out.clone(), |d| format!("{out}.{d}"))
}

fn date(v: f64, code: &str, old: bool) -> String {
    if !(0.0..2_958_466.0).contains(&v) {
        return general(v);
    }
    let secs = (v.fract() * 86_400.0).round() as i64;
    // Excel cree que 1900 fue bisiesto.
    let days = v.trunc() as i64 + if old { 1_462 } else { i64::from(v < 60.0) };
    let time = code.contains(['h', 's']);
    let hour = format!("{:02}:{:02}", secs / 3600, secs / 60 % 60);
    let hour = if code.contains('s') { format!("{hour}:{:02}", secs % 60) } else { hour };
    if !code.contains(['y', 'd']) && time {
        return hour;
    }
    let (y, m, d) = civil(days - 25_569);
    let day = format!("{y}-{m:02}-{d:02}");
    if time { format!("{day} {hour}") } else { day }
}

/// Año, mes y día de los días desde 1970 (algoritmo de Howard Hinnant).
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

/// Un CSV. El separador es el que más se repite por igual en los primeros renglones.
pub fn csv(text: &str, ext: &str) -> Sheet {
    let sep = if ext == "tsv" { '\t' } else { separator(text) };
    let mut out = Sheet::default();
    let (mut row, mut field, mut quoted, mut left) = (Vec::new(), String::new(), false, MAX_CELLS);
    let mut it = text.chars().peekable();
    let mut end = |row: &mut Vec<Cell>, field: &mut String| {
        let t = std::mem::take(field);
        if row.len() < MAX_COLS {
            let style = if is_number(&t) { cell::RIGHT } else { 0 };
            row.push(Cell { text: t.trim().chars().take(MAX_CELL).collect(), style, fill: None });
            left = left.saturating_sub(1 + t.len().min(MAX_CELL * 4) / 40);
        }
        left > 0
    };
    loop {
        let c = it.next();
        match c {
            Some('"') if quoted && it.peek() == Some(&'"') => {
                it.next();
                field.push('"');
            }
            Some('"') if quoted => quoted = false,
            Some('"') if field.trim().is_empty() => {
                field.clear();
                quoted = true;
            }
            Some(c) if quoted => field.push(c),
            Some(c) if c == sep => {
                if !end(&mut row, &mut field) {
                    out.cut = true;
                    break;
                }
            }
            Some('\r') => {}
            Some('\n') | None => {
                if !row.is_empty() || !field.is_empty() {
                    out.cut |= !end(&mut row, &mut field);
                    out.rows.push(std::mem::take(&mut row));
                }
                if c.is_none() {
                    break;
                }
                if out.rows.len() >= MAX_ROWS || out.cut {
                    out.cut |= it.peek().is_some();
                    break;
                }
            }
            Some(c) => field.push(c),
        }
    }
    let cols = out.rows.iter().map(Vec::len).max().unwrap_or(0);
    // Si arriba no hay números y abajo sí, son los títulos.
    let nums = |r: &Vec<Cell>| r.iter().any(|c| c.style & cell::RIGHT != 0);
    if out.rows.len() > 1 && !out.rows.first().is_some_and(nums) && out.rows.iter().skip(1).any(nums) {
        out.rows.iter_mut().take(1).flatten().for_each(|c| c.style |= cell::BOLD);
    }
    out.widths = guess_widths(&out.rows, cols);
    out
}

fn is_number(t: &str) -> bool {
    let t = t.trim().trim_start_matches(['-', '+', '$', '€']).trim_end_matches('%').trim();
    t.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ','))
        && t.chars().any(|c| c.is_ascii_digit())
}

fn separator(text: &str) -> char {
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).take(20).collect();
    let score = |sep: char| {
        let n = |l: &&str| {
            let mut quoted = false;
            let count = |c: &char| {
                quoted ^= *c == '"';
                *c == sep && !quoted
            };
            l.chars().filter(count).count()
        };
        let first = lines.first().map_or(0, n);
        (lines.iter().filter(|l| first > 0 && n(l) == first).count(), first)
    };
    [',', ';', '\t', '|'].into_iter().rev().max_by_key(|c| score(*c)).unwrap_or(',')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatos_de_numero() {
        for (v, code, want) in [
            (1234.5, "", "1234.5"),
            (0.1 + 0.2, "General", "0.3"),
            (1234.5, "#,##0.00", "1,234.50"),
            (-1234567.0, "$#,##0;[Red]-$#,##0", "-$1,234,567"),
            (99.5, "_-\"$\"* #,##0.00_-;-\"$\"* #,##0.00_-", "$99.50"),
            (12.0, "[$€-x-euro2] #,##0.00", "€12.00"),
            (0.125, "0.0%", "12.5%"),
            (3.0, "0\" kg\"", "3 kg"),
            (-0.001, "0.00", "0.00"),
            (46387.0, "dd/mm/yyyy", "2026-12-31"),
            (46387.75, "d-mmm-yy h:mm AM/PM", "2026-12-31 18:00"),
            (0.5, "h:mm:ss", "12:00:00"),
            (1.0, "yyyy-mm-dd", "1900-01-01"),
            (61.0, "yyyy-mm-dd", "1900-03-01"),
            (-5.0, "yyyy-mm-dd", "-5"),
        ] {
            assert_eq!(number(v, code, false), want, "{v} con {code}");
        }
        assert_eq!(number(0.0, "yyyy-mm-dd", true), "1904-01-01");
        assert_eq!(
            (place("A1"), place("bc12"), place("12"), place("ZZZZZZZZZZZZZZZZZZZ1")),
            (Some((0, 0)), Some((54, 11)), None, None)
        );
    }

    #[test]
    fn separados_por_comas() {
        let text =
            |s: &Sheet| s.rows.iter().map(|r| r.iter().map(|c| c.text.clone()).collect()).collect::<Vec<Vec<_>>>();
        let s = csv("Concepto,Monto\n\"Renta, enero\",\"1,200.50\"\n\"dijo \"\"no\"\"\",3\r\n", "csv");
        assert_eq!(text(&s), [vec!["Concepto", "Monto"], vec!["Renta, enero", "1,200.50"], vec!["dijo \"no\"", "3"]]);
        assert_eq!((s.rows[0][0].style, s.rows[1][1].style), (cell::BOLD, cell::RIGHT));
        assert_eq!(text(&csv("a;b\n1,5;2,5\n", "csv")), [["a", "b"], ["1,5", "2,5"]]);
        assert_eq!(text(&csv("a\tb\n", "tsv")), [["a", "b"]]);
        assert!(csv("", "csv").rows.is_empty() && !csv("a,b", "csv").cut);
        // Comillas sin cerrar y archivos enormes.
        assert_eq!(csv("\"abierta\na,b", "csv").rows.len(), 1);
        let big = csv(&"1,2,3\n".repeat(50_000), "csv");
        assert!(big.cut && big.rows.len() == MAX_ROWS);
    }
}
