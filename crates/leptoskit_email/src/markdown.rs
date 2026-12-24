//! Converts CommonMark/GFM Markdown into email-safe inline-styled [`Node`]s.

use markdown::ParseOptions;
use markdown::mdast::Node as MdNode;

use crate::components::CodeBlock;
use crate::components::CodeInline;
use crate::components::Em;
use crate::components::Heading;
use crate::components::HeadingLevel;
use crate::components::Hr;
use crate::components::Img;
use crate::components::Link;
use crate::components::Strong;
use crate::components::Text;
use crate::node::Element;
use crate::node::Node;

/// Parses `source` as GitHub-flavored Markdown and returns a list of
/// email-safe [`Node`]s with inline styles.
#[must_use]
pub fn markdown_to_nodes(source: &str) -> Vec<Node> {
	let Ok(ast) = markdown::to_mdast(source, &ParseOptions::gfm()) else {
		return vec![Node::Element(Text(source))];
	};
	convert_node(&ast)
}

fn convert_node(node: &MdNode) -> Vec<Node> {
	match node {
		MdNode::Root(root) => convert_children(&root.children),
		MdNode::Paragraph(paragraph) => {
			let mut el = Text("");
			el.children = convert_children(&paragraph.children);
			vec![Node::Element(el)]
		}
		MdNode::Heading(heading) => {
			let level = match heading.depth {
				1 => HeadingLevel::H1,
				2 => HeadingLevel::H2,
				3 => HeadingLevel::H3,
				4 => HeadingLevel::H4,
				5 => HeadingLevel::H5,
				_ => HeadingLevel::H6,
			};

			let mut el = Heading("").level(level);
			el.children = convert_children(&heading.children);
			vec![Node::Element(el)]
		}
		MdNode::Text(text) => vec![Node::Text(text.value.clone())],
		MdNode::Emphasis(em) => {
			let mut el = Em("");
			el.children = convert_children(&em.children);
			vec![Node::Element(el)]
		}
		MdNode::Strong(strong) => {
			let mut el = Strong("");
			el.children = convert_children(&strong.children);
			vec![Node::Element(el)]
		}
		MdNode::Delete(del) => {
			let mut el = Element::new("del");
			el.children = convert_children(&del.children);
			vec![Node::Element(el)]
		}
		MdNode::InlineCode(code) => vec![Node::Element(CodeInline(&code.value))],
		MdNode::Code(code) => {
			let mut block = CodeBlock(&code.value);
			if let Some(lang) = &code.lang {
				block = block.attr("data-language", lang.clone());
			}

			vec![Node::Element(block)]
		}
		MdNode::Link(link) => {
			let mut el = Link("", &link.url);
			el.children = convert_children(&link.children);
			vec![Node::Element(el)]
		}
		MdNode::Image(image) => vec![Node::Element(Img(&image.url, &image.alt))],
		MdNode::ThematicBreak(_) => vec![Node::Element(Hr())],
		MdNode::Break(_) => vec![Node::Element(Element::void("br"))],
		MdNode::Blockquote(quote) => {
			let mut el = Element::new("blockquote")
				.style("border-left", "3px solid #d4d4d8")
				.style("margin", "16px 0")
				.style("padding", "4px 0 4px 16px")
				.style("color", "#52525b");
			el.children = convert_children(&quote.children);
			vec![Node::Element(el)]
		}
		MdNode::List(list) => {
			let tag = if list.ordered { "ol" } else { "ul" };
			let mut el = Element::new(tag)
				.style("margin", "12px 0")
				.style("padding-left", "24px");
			el.children = convert_children(&list.children);
			vec![Node::Element(el)]
		}
		MdNode::ListItem(item) => {
			let mut el = Element::new("li")
				.style("margin", "4px 0")
				.style("font-size", "14px")
				.style("line-height", "24px");
			el.children = convert_children(&item.children);
			vec![Node::Element(el)]
		}
		_ => Vec::new(),
	}
}

fn convert_children(children: &[MdNode]) -> Vec<Node> {
	let mut out = Vec::new();

	for child in children {
		out.extend(convert_node(child));
	}

	out
}
