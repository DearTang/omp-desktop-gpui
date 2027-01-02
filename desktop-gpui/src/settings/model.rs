use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Zh,
    En,
}

impl Language {
    pub fn text(self, pair: &Label) -> &str {
        match self {
            Self::Zh => &pair.zh,
            Self::En => &pair.en,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Label {
    pub zh: String,
    pub en: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Domain {
    pub id: String,
    pub label: Label,
    #[serde(default)]
    pub icon: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Page {
    pub id: String,
    pub domain: String,
    pub label: Label,
    #[serde(default)]
    pub icon: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub id: String,
    pub domain: String,
    pub page: String,
    pub group: String,
    pub group_label: String,
    pub label: Label,
    #[serde(default)]
    pub desc: Option<Label>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub control: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Table {
    domains: Vec<Domain>,
    pages: Vec<Page>,
    fields: Vec<Field>,
}

pub struct Catalog {
    pub domains: Vec<Domain>,
    pub pages: Vec<Page>,
    pub fields: Vec<Field>,
}

impl Catalog {
    fn load() -> Self {
        let text = include_str!(concat!(env!("OUT_DIR"), "/settings-fields.json"));
        let table: Table = match serde_json::from_str(text) {
            Ok(table) => table,
            Err(error) => {
                log::error!("解析设置字段元数据失败：{error}");
                return Self {
                    domains: Vec::new(),
                    pages: Vec::new(),
                    fields: Vec::new(),
                };
            }
        };
        assert_eq!(table.domains.len(), 6);
        assert_eq!(table.pages.len(), 35);
        assert_eq!(table.fields.len(), 155);
        assert!(table.fields.iter().all(|field| {
            table
                .pages
                .iter()
                .any(|page| page.id == field.page && page.domain == field.domain)
        }));
        Self {
            domains: table.domains,
            pages: table.pages,
            fields: table.fields,
        }
    }

    pub fn get() -> &'static Self {
        static CATALOG: OnceLock<Catalog> = OnceLock::new();
        CATALOG.get_or_init(Self::load)
    }

    pub fn search(&self, query: &str, language: Language) -> Vec<&Field> {
        let terms: Vec<String> = query
            .split_whitespace()
            .map(|term| term.to_lowercase())
            .collect();
        let mut matches: Vec<(u8, &Field)> = self
            .fields
            .iter()
            .filter_map(|field| {
                let label = language.text(&field.label).to_lowercase();
                let desc = field
                    .desc
                    .as_ref()
                    .map(|value| language.text(value))
                    .unwrap_or_default()
                    .to_lowercase();
                let id = field.id.to_lowercase();
                let keywords = field.keywords.join(" ").to_lowercase();
                let haystack = format!("{label} {desc} {id} {keywords}");
                if !terms.iter().all(|term| haystack.contains(term)) {
                    return None;
                }
                let joined = terms.join(" ");
                let exact = label == joined || field.keywords.iter().any(|keyword| keyword.to_lowercase() == joined);
                // 稳定排序：精确标签/关键词 > 标签前缀 > 标签子串 > 描述/关键词/ID。
                // 这样搜“代理”时代理字段排在“子智能体”前，但搜“子代理”仍能命中它。
                let rank = if exact {
                    0
                } else if terms.first().is_some_and(|term| label.starts_with(term)) {
                    1
                } else if terms.iter().all(|term| label.contains(term)) {
                    2
                } else {
                    3
                };
                Some((rank, field))
            })
            .collect();
        matches.sort_by_key(|(rank, _)| *rank);
        matches.into_iter().map(|(_, field)| field).collect()
    }

    pub fn fields_on(&self, page: &str) -> Vec<&Field> {
        let mut fields: Vec<_> = self
            .fields
            .iter()
            .filter(|field| field.page == page)
            .collect();
        fields.sort_by_key(|field| &field.group);
        fields
    }

    pub fn page(&self, id: &str) -> Option<&Page> {
        self.pages.iter().find(|page| page.id == id)
    }

    pub fn domain_pages(&self, domain: &str) -> Vec<&Page> {
        self.pages
            .iter()
            .filter(|page| page.domain == domain)
            .collect()
    }

    pub fn groups_on(&self, page: &str) -> BTreeMap<String, Vec<&Field>> {
        let mut groups = BTreeMap::new();
        for field in self.fields_on(page) {
            groups
                .entry(field.group.clone())
                .or_insert_with(Vec::new)
                .push(field);
        }
        groups
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_complete_unique_fields() {
        let catalog = Catalog::get();
        let mut ids = std::collections::HashSet::new();
        for field in &catalog.fields {
            assert!(ids.insert(&field.id));
            assert!(catalog.page(&field.page).is_some());
        }
    }

    #[test]
    fn search_matches_label_description_id_and_keywords_in_both_languages() {
        let catalog = Catalog::get();
        assert!(!catalog.search("代理端口", Language::Zh).is_empty());
        assert!(!catalog.search("自动重试", Language::Zh).is_empty());
        assert!(!catalog.search("界面字号", Language::Zh).is_empty());
        assert!(!catalog.search("proxy port", Language::En).is_empty());
        assert!(catalog.search("", Language::Zh).len() == 155);
    }

    #[test]
    fn search_ranks_proxy_fields_before_subagents() {
        let catalog = Catalog::get();
        let ids: Vec<_> = catalog
            .search("代理", Language::Zh)
            .into_iter()
            .map(|field| field.id.as_str())
            .collect();
        let subagents = ids
            .iter()
            .position(|id| *id == "extensions.subagents.list")
            .expect("“子代理”关键词仍应命中子智能体");
        for id in [
            "general.network.enabled",
            "general.network.scheme",
            "general.network.host",
            "general.network.port",
            "general.network.username",
            "general.network.password",
            "general.network.test",
        ] {
            let position = ids
                .iter()
                .position(|item| *item == id)
                .unwrap_or_else(|| panic!("搜索“代理”应包含 {id}"));
            assert!(position < subagents, "{id} 应排在子智能体前");
        }
        assert!(!ids.contains(&"data.usage.overview"));
        assert!(catalog
            .search("子代理", Language::Zh)
            .iter()
            .any(|field| field.id == "extensions.subagents.list"));
        assert!(catalog
            .search("代理测试", Language::Zh)
            .iter()
            .any(|field| field.id == "general.network.test"));
    }
}
