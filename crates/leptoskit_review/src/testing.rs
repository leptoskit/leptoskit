//! Small trees for tests.

use leptoskit_devtools_protocol::Frame;
use leptoskit_devtools_protocol::MatchKey;
use leptoskit_devtools_protocol::Node;
use leptoskit_devtools_protocol::NodeRef;
use leptoskit_devtools_protocol::Tree;

/// An element and what is inside it, before it gets its ids.
#[derive(Clone)]
pub struct Element {
	kind: &'static str,
	component: Option<&'static str>,
	text: Option<String>,
	classes: Vec<String>,
	children: Vec<Element>,
}

impl Element {
	pub fn class(mut self, classes: &str) -> Self {
		self.classes = classes.split_whitespace().map(str::to_owned).collect();
		self
	}

	pub fn made_by(mut self, component: &'static str) -> Self {
		self.component = Some(component);
		self
	}
}

fn element(kind: &'static str, text: Option<&str>, children: Vec<Element>) -> Element {
	Element {
		kind,
		component: None,
		text: text.map(str::to_owned),
		classes: Vec::new(),
		children,
	}
}

pub fn view(children: Vec<Element>) -> Element {
	element("View", None, children)
}

pub fn text(text: &str) -> Element {
	element("Text", Some(text), Vec::new())
}

pub fn button(text: &str) -> Element {
	element("Button", Some(text), Vec::new())
}

/// A tree whose ids and keys are numbers in reading order.
pub fn tree(root: Element) -> Tree {
	let mut nodes = Vec::new();
	add(&mut nodes, None, root);
	Tree {
		root: NodeRef::Native(0),
		nodes,
	}
}

fn add(nodes: &mut Vec<Node>, parent: Option<NodeRef>, element: Element) -> NodeRef {
	let index = nodes.len();
	let id = NodeRef::Native(index as u64);
	nodes.push(Node {
		id: id.clone(),
		key: MatchKey::new(format!("k{index}")),
		parent,
		kind: element.kind.into(),
		source: None,
		component: element.component.map(str::to_owned),
		frame: Some(Frame {
			x: 0.0,
			y: index as f32 * 10.0,
			width: 100.0,
			height: 10.0,
		}),
		classes: element.classes,
		text: element.text,
		children: Vec::new(),
		styles: Vec::new(),
	});

	for child in element.children {
		let child = add(nodes, Some(id.clone()), child);
		nodes[index].children.push(child);
	}

	id
}
