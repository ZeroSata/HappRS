#[derive(Default, Debug, PartialEq)]
pub struct Metadata {
    pub updated: Option<String>,
    pub used: Option<u64>,
    pub limit: Option<u64>,
    pub unlimited: bool,
    pub expires: Option<i64>,
    pub date: Option<String>,
    pub hours: Option<u32>,
    pub notice: Option<String>,
}
#[derive(Default)]
pub struct Catalog {
    pub groups: Vec<Group>,
    pub selected: Option<i64>,
    pub expanded: bool,
}
pub struct Group {
    pub revision: i64,
    pub details: Metadata,
    pub remote: bool,
    pub id: i64,
    pub name: String,
    pub pinned: bool,
    pub folded: bool,
    pub nodes: Vec<Node>,
}
pub struct Node {
    pub region: Option<String>,
    pub id: i64,
    pub name: String,
    pub description: String,
}

impl Catalog {
    pub fn selected_name(&self) -> Option<String> {
        self.groups.iter().find_map(|g| {
            g.nodes
                .iter()
                .find(|n| Some(n.id) == self.selected)
                .map(|n| format!("{} · {}", g.name, n.name))
        })
    }
    pub fn sort(&mut self) {
        self.groups.sort_by_key(|g| (!g.pinned, g.id));
    }
}
impl Group {
    pub fn matching(&self, lowercase_query: &str) -> Vec<&Node> {
        let all = lowercase_query.is_empty() || self.name.to_lowercase().contains(lowercase_query);
        self.nodes
            .iter()
            .filter(|n| {
                all || n.name.to_lowercase().contains(lowercase_query)
                    || n.description.to_lowercase().contains(lowercase_query)
            })
            .collect()
    }
}
