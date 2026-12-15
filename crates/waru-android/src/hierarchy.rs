use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use std::collections::BTreeMap;
use waru_core::{Hierarchy, InspectError, Rect, Result, UiNode};

fn xml_error(message: impl Into<String>) -> InspectError {
    InspectError::new("hierarchy_xml", message)
}
fn attributes(
    element: &BytesStart<'_>,
    reader: &Reader<&[u8]>,
) -> Result<BTreeMap<String, String>> {
    element
        .attributes()
        .map(|a| {
            let a = a.map_err(|_| xml_error("Malformed attributes"))?;
            let key = std::str::from_utf8(a.key.as_ref())
                .map_err(|_| xml_error("Invalid attribute name"))?
                .to_owned();
            let value = a
                .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, reader.decoder())
                .map_err(|_| xml_error("Invalid attribute value"))?
                .into_owned();
            Ok((key, value))
        })
        .collect()
}
pub fn parse_bounds(raw: &str) -> Option<Rect> {
    let values: Vec<_> = raw
        .strip_prefix('[')?
        .strip_suffix(']')?
        .split("][")
        .collect();
    if values.len() != 2 {
        return None;
    }
    let point = |s: &str| -> Option<(f32, f32)> {
        let (a, b) = s.split_once(',')?;
        Some((a.parse::<i32>().ok()? as f32, b.parse::<i32>().ok()? as f32))
    };
    let (left, top) = point(values[0])?;
    let (right, bottom) = point(values[1])?;
    let r = Rect {
        left,
        top,
        right,
        bottom,
    };
    r.valid().then_some(r)
}
pub fn parse_hierarchy(xml: &[u8]) -> Result<Hierarchy> {
    if xml.len() > 16 * 1024 * 1024 {
        return Err(xml_error("Hierarchy exceeds 16 MiB"));
    }
    let mut reader = Reader::from_reader(xml);
    let mut hierarchy = Hierarchy {
        nodes: vec![],
        roots: vec![],
        rotation: None,
    };
    let mut parents = Vec::new();
    let mut opened = false;
    let mut closed = false;
    loop {
        match reader
            .read_event()
            .map_err(|_| xml_error("Malformed hierarchy XML"))?
        {
            Event::Empty(e) if e.name().as_ref() == b"hierarchy" => {
                if opened || closed {
                    return Err(xml_error("Multiple hierarchy roots"));
                }
                opened = true;
                closed = true;
                let a = attributes(&e, &reader)?;
                hierarchy.rotation = a.get("rotation").and_then(|x| x.parse::<u8>().ok());
            }
            Event::Start(e) if e.name().as_ref() == b"hierarchy" => {
                // UIAutomator emits a non-empty hierarchy root, even when it has no children.
                if opened || closed {
                    return Err(xml_error("Multiple hierarchy roots"));
                }
                opened = true;
                let a = attributes(&e, &reader)?;
                hierarchy.rotation = a.get("rotation").and_then(|x| x.parse::<u8>().ok());
            }
            event @ (Event::Start(_) | Event::Empty(_)) => {
                let empty = matches!(event, Event::Empty(_));
                let e = match event {
                    Event::Start(e) | Event::Empty(e) => e,
                    _ => unreachable!(),
                };
                if !opened || closed || e.name().as_ref() != b"node" {
                    return Err(xml_error("Unexpected element outside hierarchy"));
                }
                if hierarchy.nodes.len() >= 50_000 || parents.len() >= 512 {
                    return Err(xml_error("Hierarchy node/depth limit exceeded"));
                }
                let attrs = attributes(&e, &reader)?;
                let id = hierarchy.nodes.len();
                let parent = parents.last().copied();
                let bounds = attrs.get("bounds").and_then(|s| parse_bounds(s));
                hierarchy.nodes.push(UiNode {
                    id,
                    parent,
                    children: vec![],
                    depth: parents.len(),
                    bounds,
                    attributes: attrs,
                });
                if let Some(p) = parent {
                    hierarchy.nodes[p].children.push(id)
                } else {
                    hierarchy.roots.push(id)
                }
                if !empty {
                    parents.push(id);
                }
            }
            Event::End(e) if e.name().as_ref() == b"node" => {
                if parents.pop().is_none() {
                    return Err(xml_error("Unexpected node end"));
                }
            }
            Event::End(e) if e.name().as_ref() == b"hierarchy" => {
                if !parents.is_empty() {
                    return Err(xml_error("Unclosed nodes"));
                }
                closed = true;
            }
            Event::DocType(_) | Event::GeneralRef(_) => {
                return Err(xml_error("DTD and external entities are unsupported"));
            }
            Event::Text(t) if !t.as_ref().iter().all(u8::is_ascii_whitespace) => {
                return Err(xml_error("Unexpected hierarchy text"));
            }
            Event::Eof => break,
            Event::End(_) => return Err(xml_error("Unexpected end element")),
            _ => {}
        }
    }
    if !opened || !closed || !parents.is_empty() {
        return Err(xml_error("Incomplete hierarchy"));
    }
    Ok(hierarchy)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_unknown_and_missing_attributes() {
        let h=parse_hierarchy(br#"<hierarchy rotation="0"><node text="A &amp; B" bounds="[0,0][100,200]" future="yes"><node bounds="[4,4][2,2]"/></node></hierarchy>"#).unwrap();
        assert_eq!(h.nodes[0].attr("text"), "A & B");
        assert_eq!(h.nodes[0].attr("future"), "yes");
        assert_eq!(h.nodes[1].parent, Some(0));
        assert!(h.nodes[1].bounds.is_none());
        assert!(!h.nodes[1].attributes.contains_key("enabled"));
    }
    #[test]
    fn empty_tree_is_a_valid_capture() {
        assert!(
            parse_hierarchy(br#"<hierarchy rotation="0"/>"#)
                .unwrap()
                .nodes
                .is_empty()
        );
    }
    #[test]
    fn rejects_malformed_and_dtd() {
        for xml in [
            "<hierarchy><node></hierarchy>",
            "<!DOCTYPE hierarchy><hierarchy></hierarchy>",
            "not xml",
            "<hierarchy><node/>",
        ] {
            assert!(parse_hierarchy(xml.as_bytes()).is_err(), "{xml}");
        }
    }
}
