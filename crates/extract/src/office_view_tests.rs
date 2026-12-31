//! Word, Excel y PowerPoint por dentro, con archivos mínimos armados aquí.

use std::io::Write;
use std::path::PathBuf;

use zip::write::SimpleFileOptions;

use crate::picture::{can_thumb, picture};
use crate::view::{BlockKind, View, ViewKind, cell, style, view};
use crate::{PictureRequest, can_picture};

struct Pack {
    dir: tempfile::TempDir,
    path: PathBuf,
}

fn pack(name: &str, parts: &[(&str, &[u8])]) -> Pack {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    for (n, c) in parts {
        z.start_file(*n, SimpleFileOptions::default()).unwrap();
        z.write_all(c).unwrap();
    }
    z.finish().unwrap();
    Pack { dir, path }
}

impl Pack {
    fn view(&self) -> View {
        let _ = &self.dir;
        let ext = self.path.extension().unwrap().to_str().unwrap();
        view(&self.path, ext).unwrap_or_else(|_| panic!("no se leyó"))
    }

    fn draw(&self, page: usize) -> Result<(image::RgbImage, usize), String> {
        let ext = self.path.extension().unwrap().to_str().unwrap();
        let r = PictureRequest { page, px: 400, jpeg: false };
        let p = picture(&self.path, ext, r).map_err(|e| e.to_string())?;
        Ok((image::load_from_memory(&p.data).unwrap().into_rgb8(), p.pages))
    }
}

fn png() -> Vec<u8> {
    let mut v = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(40, 20, image::Rgb([200, 20, 20])).write_to(&mut v, image::ImageFormat::Png).unwrap();
    v.into_inner()
}

const RELS: &str = r#"<Relationships>
  <Relationship Id="r1" Target="media/a.png"/><Relationship Id="r2" Target="media/no.png"/>
</Relationships>"#;

#[test]
fn word_con_formato() {
    let doc = r#"<w:document><w:body>
      <w:p><w:pPr><w:pStyle w:val="T1"/><w:jc w:val="center"/></w:pPr><w:r><w:t>Contrato</w:t></w:r></w:p>
      <w:p><w:r><w:t xml:space="preserve">Uno </w:t></w:r><w:r><w:rPr><w:b/><w:u w:val="single"/></w:rPr><w:t>dos</w:t></w:r>
        <w:del><w:r><w:t>borrado</w:t></w:r></w:del><w:r><w:rPr><w:vanish/></w:rPr><w:t>oculto</w:t></w:r></w:p>
      <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="5"/></w:numPr></w:pPr><w:r><w:t>primero</w:t></w:r></w:p>
      <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="5"/></w:numPr></w:pPr><w:r><w:t>dentro</w:t></w:r></w:p>
      <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="5"/></w:numPr></w:pPr><w:r><w:t>segundo</w:t></w:r></w:p>
      <w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>ancha</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
      <w:p><w:r><w:drawing><wp:extent cx="1270000" cy="635000"/><a:blip r:embed="r1"/></w:drawing></w:r></w:p>
      <w:p><w:r><w:drawing><a:blip r:embed="r2"/></w:drawing></w:r></w:p>
    </w:body></w:document>"#;
    // El estilo base se hereda a sí mismo.
    let styles =
        r#"<w:styles><w:style w:styleId="T1"><w:name w:val="heading 1"/><w:basedOn w:val="T1"/></w:style></w:styles>"#;
    let numbering = r#"<w:numbering><w:abstractNum w:abstractNumId="0">
        <w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
        <w:lvl w:ilvl="1"><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2)"/></w:lvl>
      </w:abstractNum><w:num w:numId="5"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#;
    let p = pack(
        "a.docx",
        &[
            ("word/document.xml", doc.as_bytes()),
            ("word/styles.xml", styles.as_bytes()),
            ("word/numbering.xml", numbering.as_bytes()),
            ("word/_rels/document.xml.rels", RELS.as_bytes()),
            ("word/media/a.png", &png()),
        ],
    );
    let v = p.view();
    assert_eq!(v.kind, ViewKind::Documento);
    let b = &v.blocks;
    assert_eq!((b[0].kind, b[0].align, b[0].text.as_str()), (BlockKind::Titulo(1), 1, "Contrato"));
    assert_eq!((b[1].text.as_str(), &b[1].spans), ("Uno dos", &vec![(4, 7, style::BOLD | style::UNDER)]));
    let marks: Vec<_> = b[2..5].iter().map(|b| (b.mark.as_str(), b.depth)).collect();
    assert_eq!(marks, [("1.", 1), ("a)", 2), ("2.", 1)]);
    let cells: Vec<&str> = b[5].cells.iter().map(|c| c.0.as_str()).collect();
    assert_eq!((b[5].kind, cells), (BlockKind::Tabla(2), vec!["ancha", "", "a", "b"]));
    assert_eq!((b[6].kind, b[7].kind), (BlockKind::Imagen(0, 100), BlockKind::Imagen(1, 0)));
    assert!(v.images[0].0.starts_with(b"\xff\xd8") && v.images[1].0.is_empty());
    let (img, _) = p.draw(0).unwrap();
    assert!(img.pixels().any(|p| p.0[0] > 180 && p.0[1] < 60), "la foto sale en la miniatura");
}

#[test]
fn excel_como_se_ve() {
    let book = r#"<workbook><sheets><sheet name="Gastos" r:id="r1"/><sheet name="Oculta" state="hidden" r:id="r1"/></sheets></workbook>"#;
    let rels = r#"<Relationships><Relationship Id="r1" Target="worksheets/sheet1.xml"/></Relationships>"#;
    let strings =
        "<sst><si><t>Monto</t></si><si><r><t>Ren</t></r><r><t>ta &amp; más</t></r><rPh><t>no</t></rPh></si></sst>";
    let styles = r#"<styleSheet><numFmts><numFmt numFmtId="170" formatCode="&quot;$&quot;#,##0.00"/></numFmts>
      <fonts><font/><font><b/></font></fonts>
      <fills><fill/><fill><patternFill patternType="solid"><fgColor rgb="FF1F4E78"/></patternFill></fill></fills>
      <cellXfs><xf/><xf fontId="1" fillId="1"/><xf numFmtId="170"/><xf numFmtId="14"/></cellXfs></styleSheet>"#;
    let sheet = r#"<worksheet><cols><col min="1" max="1" width="30"/><col min="2" max="2" width="9" hidden="1"/></cols><sheetData>
      <row r="1"><c r="A1" t="s" s="1"><v>0</v></c></row>
      <row r="3"><c r="A3" t="s"><v>1</v></c><c r="C3" s="2"><v>1234.5</v></c><c r="D3" s="3"><v>46387</v></c>
        <c r="E3" t="s"><v>99</v></c><c r="F3" t="b"><v>1</v></c></row>
    </sheetData></worksheet>"#;
    let p = pack(
        "a.xlsx",
        &[
            ("xl/workbook.xml", book.as_bytes()),
            ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
            ("xl/sharedStrings.xml", strings.as_bytes()),
            ("xl/styles.xml", styles.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
        ],
    );
    let v = p.view();
    assert_eq!((v.kind, v.sheets.len(), v.sheets[0].name.as_str()), (ViewKind::Hoja, 1, "Gastos"));
    let s = &v.sheets[0];
    assert_eq!((s.rows.len(), s.rows[1].len(), s.widths[0], s.widths[1]), (3, 0, 30.0, 0.0));
    let head = &s.rows[0][0];
    assert_eq!((head.text.as_str(), head.style, head.fill), ("Monto", cell::BOLD, Some([0x1f, 0x4e, 0x78])));
    let row: Vec<&str> = s.rows[2].iter().map(|c| c.text.as_str()).collect();
    assert_eq!(row, ["Renta & más", "", "$1,234.50", "2026-12-31", "", "TRUE"]);
    assert!(p.draw(0).unwrap().0.pixels().any(|p| p.0 == [0x1f, 0x4e, 0x78]));
}

#[test]
fn powerpoint_hereda_de_su_diseno() {
    let show = r#"<p:presentation><p:sldIdLst><p:sldId id="256" r:id="r1"/><p:sldId id="257" r:id="r2"/></p:sldIdLst><p:sldSz cx="8000000" cy="4000000"/></p:presentation>"#;
    let rel = |id: &str, to: &str| format!(r#"<Relationships><Relationship Id="{id}" Target="{to}"/></Relationships>"#);
    let show_rels = r#"<Relationships><Relationship Id="r1" Target="slides/slide1.xml"/><Relationship Id="r2" Target="slides/slide2.xml"/></Relationships>"#;
    let one = r#"<p:sld><p:cSld><p:spTree><p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr/>
      <p:txBody><a:bodyPr/><a:p><a:r><a:t>MMMMMM</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#;
    let two = r#"<p:sld><p:cSld><p:bg><p:bgPr><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill></p:bgPr></p:bg><p:spTree/></p:cSld></p:sld>"#;
    // El lugar del título sale del diseño; el color, del patrón y su tema.
    let layout = r#"<p:sldLayout><p:cSld><p:spTree><p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="4000000" y="0"/><a:ext cx="4000000" cy="4000000"/></a:xfrm></p:spPr></p:sp></p:spTree></p:cSld></p:sldLayout>"#;
    let master = r#"<p:sldMaster><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree/></p:cSld>
      <p:clrMap bg1="dk1" tx1="lt1"/><p:txStyles><p:titleStyle><a:lvl1pPr><a:defRPr sz="4000"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></a:defRPr></a:lvl1pPr></p:titleStyle></p:txStyles></p:sldMaster>"#;
    let theme = r#"<a:theme><a:themeElements><a:clrScheme><a:dk1><a:srgbClr val="000040"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
      <a:accent1><a:srgbClr val="FF0000"/></a:accent1></a:clrScheme></a:themeElements></a:theme>"#;
    let layout_rel = rel("r1", "../slideLayouts/slideLayout1.xml");
    let p = pack(
        "a.pptx",
        &[
            ("ppt/presentation.xml", show.as_bytes()),
            ("ppt/_rels/presentation.xml.rels", show_rels.as_bytes()),
            ("ppt/slides/slide1.xml", one.as_bytes()),
            ("ppt/slides/slide2.xml", two.as_bytes()),
            ("ppt/slides/_rels/slide1.xml.rels", layout_rel.as_bytes()),
            ("ppt/slideLayouts/slideLayout1.xml", layout.as_bytes()),
            ("ppt/slideLayouts/_rels/slideLayout1.xml.rels", rel("r1", "../slideMasters/slideMaster1.xml").as_bytes()),
            ("ppt/slideMasters/slideMaster1.xml", master.as_bytes()),
            ("ppt/slideMasters/_rels/slideMaster1.xml.rels", rel("r1", "../theme/theme1.xml").as_bytes()),
            ("ppt/theme/theme1.xml", theme.as_bytes()),
        ],
    );
    let (img, pages) = p.draw(0).unwrap();
    assert_eq!((img.dimensions(), pages), ((400, 200), 2));
    assert_eq!(img.get_pixel(5, 5).0, [0, 0, 0x40], "el fondo del patrón, por el tema");
    let red: Vec<u32> = img.enumerate_pixels().filter(|(_, _, p)| p.0[0] > 200).map(|(x, _, _)| x).collect();
    assert!(red.len() > 50 && red.iter().all(|x| *x >= 200), "el título, a la derecha y en rojo");
    assert_eq!(p.draw(1).unwrap().0.get_pixel(5, 5).0, [0, 255, 0]);
    assert!(p.draw(99).is_ok(), "una página de más es la última");
}

#[test]
fn lo_danado_no_truena() {
    let deep = format!("<w:document><w:body>{}", "<w:tbl><w:tr><w:tc>".repeat(20_000));
    let v = pack("a.docx", &[("word/document.xml", deep.as_bytes())]).view();
    assert_eq!(v.kind, ViewKind::Documento);
    // Letras de más: se corta y se dice.
    let big =
        format!("<w:document><w:body>{}</w:body></w:document>", "<w:p><w:r><w:t>hola</w:t></w:r></w:p>".repeat(90_000));
    assert!(pack("a.docx", &[("word/document.xml", big.as_bytes())]).view().cut);
    for name in ["a.docx", "a.xlsx", "a.pptx", "a.odt"] {
        assert!(pack(name, &[("nada.xml", b"<a/>")]).draw(0).is_err(), "{name}");
    }
    let show =
        r#"<p:presentation><p:sldIdLst><p:sldId r:id="r1"/></p:sldIdLst><p:sldSz cx="-1" cy="NaN"/></p:presentation>"#;
    let rels = r#"<Relationships><Relationship Id="r1" Target="slides/s.xml"/></Relationships>"#;
    let sp = r#"<p:sp><p:spPr><a:xfrm rot="9e30"><a:off x="-9e30" y="inf"/><a:ext cx="9e30" cy="0"/></a:xfrm><a:prstGeom prst="hexagon"/>
      <a:solidFill><a:srgbClr val="ñañaña"/></a:solidFill><a:ln w="9e30"/></p:spPr><p:txBody><a:bodyPr lIns="9e30"/><a:p><a:r><a:rPr sz="0"/><a:t>x</a:t></a:r></a:p></p:txBody></p:sp>"#;
    let slide = format!("<p:sld><p:cSld><p:spTree>{sp}{}{sp}", "<p:grpSp>".repeat(9_000));
    let p = pack(
        "a.pptx",
        &[
            ("ppt/presentation.xml", show.as_bytes()),
            ("ppt/_rels/presentation.xml.rels", rels.as_bytes()),
            ("ppt/slides/s.xml", slide.as_bytes()),
        ],
    );
    assert!(p.draw(0).is_ok());
}

#[test]
fn que_tiene_miniatura() {
    for e in ["txt", "md", "csv", "docx", "xlsx", "pptx", "rs", "odt", "pdf", "png"] {
        assert!(can_thumb(e), "{e}");
    }
    assert!(can_picture("pptx") && !can_picture("docx") && !can_thumb("exe"));
}
