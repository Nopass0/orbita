use super::*;
use crate::{Kind, package::Output, xml::esc};
use std::fmt::Write as _;

const GROUP: &str =
    r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#;
const MAP: &str = r#"<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>"#;

fn ns() -> String {
    format!(r#"xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{REL}""#)
}

fn common(out: &mut Output) -> Result<()> {
    out.part(
        "ppt/theme/theme1.xml",
        "theme+xml",
        include_str!("theme.xml"),
    )?;
    // A neutral template also works for slides added by another editor.
    // Each saved slide supplies its own colors for these same placeholders.
    let [bg, title, body, _] = Theme::Paper.colors();
    let mut fields = String::new();
    shape(&mut fields, true, None, title)?;
    shape(&mut fields, false, None, body)?;
    let master = "ppt/slideMasters/slideMaster1.xml";
    out.part(master,"presentationml.slideMaster+xml",&format!(
        r#"<p:sldMaster {}><p:cSld>
        <p:bg><p:bgPr><a:solidFill><a:srgbClr val="{bg:06X}"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>
        <p:spTree>{GROUP}{fields}</p:spTree></p:cSld>
        <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
        <p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst>
        <p:txStyles><p:titleStyle/><p:bodyStyle/><p:otherStyle/></p:txStyles>
        </p:sldMaster>"#,ns()))?;
    out.links(
        master,
        &[
            ("slideLayout", "../slideLayouts/slideLayout1.xml"),
            ("theme", "../theme/theme1.xml"),
        ],
    )?;
    let layout = "ppt/slideLayouts/slideLayout1.xml";
    out.part(layout,"presentationml.slideLayout+xml",&format!(
        r#"<p:sldLayout {} type="tx" preserve="1"><p:cSld name="Orbita"><p:spTree>{GROUP}{fields}</p:spTree></p:cSld>{MAP}</p:sldLayout>"#,ns()))?;
    out.links(
        layout,
        &[("slideMaster", "../slideMasters/slideMaster1.xml")],
    )
}

fn shape(text: &mut String, title: bool, content: Option<&str>, color: u32) -> Result<()> {
    let (id, role, placeholder, y, h, size, bold) = if title {
        (
            3,
            "Title",
            r#"<p:ph type="title" idx="0"/>"#,
            1_210_000,
            1_550_000,
            4200,
            1,
        )
    } else {
        (
            4,
            "Body",
            r#"<p:ph type="body" idx="1"/>"#,
            2_990_000,
            3_050_000,
            2500,
            0,
        )
    };
    // Editors can replace the runs when the user overwrites a placeholder.
    // Keep the same font and color on its default paragraph level.
    let font = format!(
        r#"<a:solidFill><a:srgbClr val="{color:06X}"/></a:solidFill><a:latin typeface="Arial"/>"#
    );
    write!(text,r#"<p:sp>
     <p:nvSpPr><p:cNvPr id="{id}" name="Orbita {role}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr>{placeholder}</p:nvPr></p:nvSpPr>
     <p:spPr><a:xfrm><a:off x="960000" y="{y}"/><a:ext cx="10272000" cy="{h}"/></a:xfrm>
     <a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/><a:ln><a:noFill/></a:ln></p:spPr>
     <p:txBody><a:bodyPr lIns="0" rIns="0" tIns="0" bIns="0" wrap="square"><a:normAutofit/></a:bodyPr>
     <a:lstStyle><a:lvl1pPr><a:buNone/><a:defRPr sz="{size}" b="{bold}">{font}</a:defRPr></a:lvl1pPr></a:lstStyle>"#).unwrap();
    if let Some(content) = content {
        for line in content.split('\n') {
            write!(text,r#"<a:p><a:r><a:rPr sz="{size}" b="{bold}">{font}</a:rPr><a:t>{}</a:t></a:r></a:p>"#,esc(line)?).unwrap();
        }
    } else {
        text.push_str("<a:p/>");
    }
    text.push_str("</p:txBody></p:sp>");
    Ok(())
}

impl Slide {
    fn xml(&self) -> Result<String> {
        let [bg, title, body, divider] = self.theme.colors();
        let mut data = format!(
            r#"<p:sld {}><p:cSld>
            <p:bg><p:bgPr><a:solidFill><a:srgbClr val="{bg:06X}"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>
            <p:spTree>{GROUP}<p:sp><p:nvSpPr><p:cNvPr id="2" name="Accent"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
            <p:spPr><a:xfrm><a:off x="960000" y="730000"/><a:ext cx="1050000" cy="68000"/></a:xfrm>
            <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
            <a:solidFill><a:srgbClr val="{divider:06X}"/></a:solidFill>
            <a:ln><a:noFill/></a:ln></p:spPr></p:sp>"#,
            ns()
        );
        shape(&mut data, true, Some(&self.title), title)?;
        shape(&mut data, false, Some(&self.body), body)?;
        write!(data, "</p:spTree></p:cSld>{MAP}</p:sld>").unwrap();
        Ok(data)
    }
}

impl Presentation {
    pub(crate) fn write(&self, out: &mut Output) -> Result<()> {
        self.check()?;
        common(out)?;
        let mut pres = format!(
            r#"<p:presentation {}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>"#,
            ns()
        );
        let mut paths = Vec::new();
        for (i, slide) in self.slides.iter().enumerate() {
            write!(pres, r#"<p:sldId id="{}" r:id="rId{}"/>"#, i + 256, i + 2).unwrap();
            let name = format!("slides/slide{}.xml", i + 1);
            let path = format!("ppt/{name}");
            out.part(&path, "presentationml.slide+xml", &slide.xml()?)?;
            out.links(
                &path,
                &[("slideLayout", "../slideLayouts/slideLayout1.xml")],
            )?;
            paths.push(name);
        }
        pres.push_str(r#"</p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#);
        let path = Kind::Slides.main_part();
        out.part(path, Kind::Slides.main_type(), &pres)?;
        let mut refs = vec![("slideMaster", "slideMasters/slideMaster1.xml")];
        refs.extend(paths.iter().map(|name| ("slide", name.as_str())));
        out.links(path, &refs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::File;

    #[test]
    fn slide_layout_and_master_share_editable_fields() {
        let file = File::Slides(Presentation {
            slides: vec![Slide {
                title: String::new(),
                body: "Текст".into(),
                theme: Theme::Night,
            }],
        });
        let bytes = file.save().unwrap();
        let (input, _, _) = Input::open(&bytes).unwrap();
        for (path, colors, body) in [
            ("ppt/slides/slide1.xml", Theme::Night.colors(), "Текст"),
            (
                "ppt/slideLayouts/slideLayout1.xml",
                Theme::Paper.colors(),
                "",
            ),
            (
                "ppt/slideMasters/slideMaster1.xml",
                Theme::Paper.colors(),
                "",
            ),
        ] {
            let data = input.text(path).unwrap();
            let doc = xml::parse(&data).unwrap();
            let root = doc.root_element();
            if root.has_tag_name((P, "sldLayout")) {
                assert_eq!(root.attribute("type"), Some("tx"));
            }
            let fields: Vec<_> = root
                .descendants()
                .filter(|n| n.has_tag_name((P, "ph")))
                .collect();
            assert_eq!(fields.len(), 2);
            for (ph, (role, index, value, color)) in fields.into_iter().zip([
                ("title", "0", "", colors[1]),
                ("body", "1", body, colors[2]),
            ]) {
                assert_eq!(ph.attribute("type"), Some(role));
                assert_eq!(ph.attribute("idx"), Some(index));
                let shape = ph.ancestors().find(|n| n.has_tag_name((P, "sp"))).unwrap();
                let text = child(shape, P, "txBody").unwrap();
                assert_eq!(shape_text(text), value);
                let defaults = child(text, A, "lstStyle").unwrap();
                let rgb = defaults
                    .descendants()
                    .find(|n| n.has_tag_name((A, "srgbClr")))
                    .unwrap();
                assert_eq!(rgb.attribute("val").unwrap(), format!("{color:06X}"));
            }
        }
        assert_eq!(File::open(&bytes).unwrap(), file);
    }

    #[test]
    fn slide_order_paragraphs_and_themes() {
        let slides = (0..12)
            .map(|id| Slide {
                title: format!("Слайд {id}"),
                body: "A < B\n\nLine & text".into(),
                theme: if id % 2 == 0 {
                    Theme::Night
                } else {
                    Theme::Iris
                },
            })
            .collect();
        let file = File::Slides(Presentation { slides });
        assert_eq!(File::open(&file.save().unwrap()).unwrap(), file);
    }
}
