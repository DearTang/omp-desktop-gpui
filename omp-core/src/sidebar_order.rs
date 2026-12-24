//! 侧栏排序纯逻辑：项目顺序、时间线打平、标签两级分组。

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// 顺序表未包含的项目放在哪里。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Unlisted {
    #[default]
    Last,
    First,
}

/// 未打标签项目的哨兵键。
pub const UNTAGGED_KEY: &str = "__untagged__";

/// 具有路径的项目分组。
pub trait ProjectGroup {
    fn cwd(&self) -> &str;
}

impl<T: ProjectGroup> ProjectGroup for &T {
    fn cwd(&self) -> &str {
        (*self).cwd()
    }
}

/// 带会话列表的项目分组。
pub trait OrderableGroup: ProjectGroup {
    type Task: TimedTask;

    fn tasks(&self) -> &[Self::Task];
}

/// 时间线条目，借用原分组和会话，不复制数据。
pub struct TimedEntry<'a, T> {
    pub cwd: &'a str,
    pub task: &'a T,
}

/// 标签及其项目分组。
#[derive(Debug)]
pub struct TagGroup<T> {
    pub tag: String,
    pub projects: Vec<T>,
}

/// 返回按给定顺序排列的分组位置，以及未列出分组的位置。
///
/// 重复 cwd 与 JS Map 一致：位置取首次出现处，值取最后一次分组；顺序表重复项只消费一次。
fn ordered_positions<'a>(
    len: usize,
    path_at: impl Fn(usize) -> &'a str,
    order: &[String],
    unlisted: Unlisted,
) -> (Vec<usize>, Vec<usize>) {
    let mut positions: Vec<Option<usize>> = (0..len).map(Some).collect();
    let mut by_path = HashMap::new();
    for index in 0..len {
        let path = path_at(index);
        if let Some(slot) = by_path.get(path) {
            positions[index] = None;
            positions[*slot] = Some(index);
        } else {
            by_path.insert(path, index);
        }
    }

    let mut ordered = Vec::new();
    for cwd in order {
        let Some(position) = by_path.remove(cwd.as_str()) else {
            continue;
        };
        if let Some(index) = positions[position].take() {
            ordered.push(index);
        }
    }
    let rest: Vec<usize> = positions.iter().filter_map(|index| *index).collect();
    match unlisted {
        Unlisted::First => {
            let mut result = rest;
            result.extend(ordered);
            (result, Vec::new())
        }
        Unlisted::Last => (ordered, rest),
    }
}

/// 按持久化顺序重排项目；失效键跳过，未登记项默认追加末尾。
///
/// 空顺序借用原切片（与 TS 返回同一数组等价）；非空时克隆原分组对象，仅调整顺序。
pub fn order_projects<'a, T: ProjectGroup + Clone>(
    groups: &'a [T],
    order: &[String],
    unlisted: Unlisted,
) -> Cow<'a, [T]> {
    if order.is_empty() {
        return Cow::Borrowed(groups);
    }
    let (positions, rest) =
        ordered_positions(groups.len(), |index| groups[index].cwd(), order, unlisted);
    Cow::Owned(
        positions
            .into_iter()
            .chain(rest)
            .map(|index| groups[index].clone())
            .collect(),
    )
}

/// 可见项目的新顺序填回完整顺序，不可见槽位及剩余队列原位保留。
pub fn merge_project_order(all: &[String], visible_order: &[String]) -> Vec<String> {
    let visible: HashSet<&str> = visible_order.iter().map(String::as_str).collect();
    let mut queue: VecDeque<&String> = visible_order.iter().collect();
    let mut merged: Vec<String> = all
        .iter()
        .map(|cwd| {
            if visible.contains(cwd.as_str()) {
                queue.pop_front().unwrap_or(cwd).clone()
            } else {
                cwd.clone()
            }
        })
        .collect();
    merged.extend(queue.into_iter().cloned());
    merged
}

/// 新项目补到表头；没有新项目返回 `None`，避免无意义写盘。
pub fn adopt_new_projects(order: &[String], visible_order: &[String]) -> Option<Vec<String>> {
    if order.is_empty() {
        return (!visible_order.is_empty()).then(|| visible_order.to_vec());
    }
    let known: HashSet<&str> = order.iter().map(String::as_str).collect();
    let mut result: Vec<String> = visible_order
        .iter()
        .filter(|cwd| !known.contains(cwd.as_str()))
        .cloned()
        .collect();
    if result.is_empty() {
        return None;
    }
    result.extend_from_slice(order);
    Some(result)
}

/// 补入已登记但尚无会话且未归档的项目，只追加到末尾。
///
/// 无需补入时借用原切片（与 TS 不复制数组等价）。
pub fn merge_registered_projects<'a, T, A, M>(
    groups: &'a [T],
    registered_paths: &[String],
    is_archived: A,
    make_empty: M,
) -> Cow<'a, [T]>
where
    T: ProjectGroup + Clone,
    A: Fn(&str) -> bool,
    M: Fn(&str) -> T,
{
    let known: HashSet<&str> = groups.iter().map(ProjectGroup::cwd).collect();
    let mut extra = Vec::new();
    let mut known = known;
    for cwd in registered_paths {
        if known.contains(cwd.as_str()) || is_archived(cwd) {
            continue;
        }
        known.insert(cwd);
        extra.push(make_empty(cwd));
    }
    if extra.is_empty() {
        Cow::Borrowed(groups)
    } else {
        let mut result = groups.to_vec();
        result.extend(extra);
        Cow::Owned(result)
    }
}

/// 打平会话并按修改时间降序；同时间保持原分组、组内顺序。
pub fn flatten_by_time<'a, G>(groups: &'a [G]) -> Vec<TimedEntry<'a, G::Task>>
where
    G: OrderableGroup,
{
    let mut entries = Vec::new();
    for group in groups {
        entries.extend(group.tasks().iter().map(|task| TimedEntry {
            cwd: group.cwd(),
            task,
        }));
    }
    entries.sort_by(|left, right| right.task.modified().cmp(&left.task.modified()));
    entries
}

/// 带修改时间的会话。
pub trait TimedTask {
    fn modified(&self) -> i64;
}

/// 带可选标签的项目。
pub trait TaggedProject: ProjectGroup {
    fn tags(&self) -> &[String];
}

/// shortcut: 仅做 Unicode 小写折叠与原字符串次级比较，不等价于完整 localeCompare；需要严格本地化规则时再引入 ICU。
fn compare_tag_names(left: &str, right: &str) -> Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| left.cmp(right))
}

/// 标签做顶层、项目做第二层；多标签项目在多个组重复，未标签组默认沉底。
pub fn build_tag_groups<T: TaggedProject + Clone>(
    groups: &[T],
    tag_order: &[String],
    tag_project_order: &BTreeMap<String, Vec<String>>,
) -> Vec<TagGroup<T>> {
    let mut by_tag: Vec<(String, Vec<usize>)> = Vec::new();
    let mut tag_positions: HashMap<&str, usize> = HashMap::new();
    let untagged = [UNTAGGED_KEY.to_string()];
    for (index, group) in groups.iter().enumerate() {
        let tags = group.tags();
        for tag in if tags.is_empty() { &untagged[..] } else { tags } {
            let position = *tag_positions.entry(tag.as_str()).or_insert_with(|| {
                by_tag.push((tag.clone(), Vec::new()));
                by_tag.len() - 1
            });
            by_tag[position].1.push(index);
        }
    }

    let mut named: Vec<usize> = by_tag
        .iter()
        .enumerate()
        .filter(|(_, (tag, _))| tag != UNTAGGED_KEY)
        .map(|(index, _)| index)
        .collect();
    named.sort_by(|left, right| compare_tag_names(&by_tag[*left].0, &by_tag[*right].0));
    if let Some(position) = by_tag.iter().position(|(tag, _)| tag == UNTAGGED_KEY) {
        named.push(position);
    }

    let default_paths: Vec<String> = named.iter().map(|&index| by_tag[index].0.clone()).collect();
    let (positions, rest) = if tag_order.is_empty() {
        (named, Vec::new())
    } else {
        ordered_positions(
            default_paths.len(),
            |index| &default_paths[index],
            tag_order,
            Unlisted::Last,
        )
    };

    positions
        .into_iter()
        .chain(rest)
        .map(|position| {
            let (tag, projects) = &by_tag[position];
            let project_paths: Vec<String> = projects
                .iter()
                .map(|&index| groups[index].cwd().to_string())
                .collect();
            let order = tag_project_order.get(tag).map(Vec::as_slice).unwrap_or(&[]);
            let (positions, rest) = ordered_positions(
                projects.len(),
                |index| &project_paths[index],
                order,
                Unlisted::First,
            );
            TagGroup {
                tag: tag.clone(),
                projects: positions
                    .into_iter()
                    .chain(rest)
                    .map(|index| groups[projects[index]].clone())
                    .collect(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Task {
        id: String,
        modified: i64,
    }

    impl TimedTask for Task {
        fn modified(&self) -> i64 {
            self.modified
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Group {
        cwd: String,
        tasks: Vec<Task>,
        tags: Vec<String>,
    }

    impl ProjectGroup for Group {
        fn cwd(&self) -> &str {
            &self.cwd
        }
    }

    impl OrderableGroup for Group {
        type Task = Task;

        fn tasks(&self) -> &[Task] {
            &self.tasks
        }
    }

    impl ProjectGroup for (&Group, &[String]) {
        fn cwd(&self) -> &str {
            self.0.cwd()
        }
    }

    impl TaggedProject for (&Group, &[String]) {
        fn tags(&self) -> &[String] {
            self.1
        }
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    fn group(cwd: &str, tasks: &[(&str, i64)]) -> Group {
        Group {
            cwd: cwd.to_string(),
            tasks: tasks
                .iter()
                .map(|(id, modified)| Task {
                    id: (*id).to_string(),
                    modified: *modified,
                })
                .collect(),
            tags: Vec::new(),
        }
    }

    fn paths<T: ProjectGroup>(groups: &[T]) -> Vec<&str> {
        groups.iter().map(ProjectGroup::cwd).collect()
    }

    fn tag_projects(groups: &[Group]) -> Vec<Vec<String>> {
        groups.iter().map(|group| group.tags.clone()).collect()
    }

    fn tagged<'a>(groups: &'a [Group], tags: &'a [Vec<String>]) -> Vec<(&'a Group, &'a [String])> {
        groups
            .iter()
            .zip(tags)
            .map(|(group, tags)| (group, tags.as_slice()))
            .collect()
    }

    #[test]
    fn 项目按持久化顺序重排未登记项追加末尾() {
        let groups = vec![
            group("a", &[]),
            group("b", &[]),
            group("c", &[]),
            group("d", &[]),
        ];
        assert_eq!(
            paths(&order_projects(
                &groups,
                &strings(&["c", "a"]),
                Unlisted::Last
            )),
            ["c", "a", "b", "d"]
        );
    }

    #[test]
    fn 未登记项目置顶且保持相对顺序() {
        let groups = vec![
            group("new2", &[]),
            group("a", &[]),
            group("new1", &[]),
            group("c", &[]),
        ];
        assert_eq!(
            paths(&order_projects(
                &groups,
                &strings(&["c", "a"]),
                Unlisted::First
            )),
            ["new2", "new1", "c", "a"]
        );
    }

    #[test]
    fn 失效顺序键跳过() {
        let groups = vec![group("a", &[]), group("b", &[])];
        assert_eq!(
            paths(&order_projects(
                &groups,
                &strings(&["gone", "b", "a"]),
                Unlisted::Last
            )),
            ["b", "a"]
        );
    }

    #[test]
    fn 空顺序借用原分组() {
        let groups = vec![group("a", &[]), group("b", &[])];
        for unlisted in [Unlisted::Last, Unlisted::First] {
            let ordered = order_projects(&groups, &[], unlisted);
            assert!(matches!(ordered, Cow::Borrowed(_)));
            assert_eq!(ordered.as_ptr(), groups.as_ptr());
        }
    }

    #[test]
    fn 空顺序表固化可见顺序() {
        assert_eq!(
            adopt_new_projects(&[], &strings(&["a", "b"])),
            Some(strings(&["a", "b"]))
        );
    }

    #[test]
    fn 新项目补表头且既有顺序不变() {
        assert_eq!(
            adopt_new_projects(&strings(&["a", "b"]), &strings(&["new2", "a", "new1", "b"])),
            Some(strings(&["new2", "new1", "a", "b"]))
        );
    }

    #[test]
    fn 顺序已覆盖可见项目不写盘() {
        assert_eq!(
            adopt_new_projects(&strings(&["a", "b"]), &strings(&["b", "a"])),
            None
        );
    }

    #[test]
    fn 暂时不可见老项目留在原位() {
        assert_eq!(
            adopt_new_projects(&strings(&["a", "hidden", "b"]), &strings(&["b", "a"])),
            None
        );
        assert_eq!(
            adopt_new_projects(&strings(&["a", "hidden", "b"]), &strings(&["new", "b"])),
            Some(strings(&["new", "a", "hidden", "b"]))
        );
    }

    #[test]
    fn 空顺序表且无可见项目不产生快照() {
        assert_eq!(adopt_new_projects(&[], &[]), None);
    }

    #[test]
    fn 补表后扫描顺序变化不插队() {
        let order =
            adopt_new_projects(&strings(&["a", "b"]), &strings(&["n2", "a", "n1", "b"])).unwrap();
        let groups = vec![
            group("b", &[]),
            group("n1", &[]),
            group("a", &[]),
            group("n2", &[]),
        ];
        assert_eq!(
            paths(&order_projects(&groups, &order, Unlisted::First)),
            ["n2", "n1", "a", "b"]
        );
    }

    #[test]
    fn 拖拽可见项目落位不可见项目留原位() {
        assert_eq!(
            merge_project_order(&strings(&["a", "b", "c", "d", "e"]), &strings(&["c", "a"])),
            strings(&["c", "b", "a", "d", "e"])
        );
    }

    #[test]
    fn 全部可见时等价直接覆盖() {
        assert_eq!(
            merge_project_order(&strings(&["a", "b", "c"]), &strings(&["c", "a", "b"])),
            strings(&["c", "a", "b"])
        );
    }

    #[test]
    fn 新可见项没有槽位时按拖出顺序追加() {
        assert_eq!(
            merge_project_order(&[], &strings(&["a", "b"])),
            strings(&["a", "b"])
        );
        assert_eq!(
            merge_project_order(&strings(&["x"]), &strings(&["a", "b"])),
            strings(&["x", "a", "b"])
        );
    }

    #[test]
    fn 新项目落到老顺序第一个可见槽位() {
        assert_eq!(
            merge_project_order(&strings(&["x", "y"]), &strings(&["a", "y"])),
            strings(&["x", "a", "y"])
        );
    }

    #[test]
    fn 已登记无会话项目补成空分组() {
        let groups = vec![group("a", &[("x", 1)])];
        let merged = merge_registered_projects(
            &groups,
            &strings(&["a", "b"]),
            |_| false,
            |cwd| group(cwd, &[]),
        );
        assert_eq!(paths(&merged), ["a", "b"]);
        assert!(merged[1].tasks.is_empty());
    }

    #[test]
    fn 归档项目不补已有分组保持原对象() {
        let groups = vec![group("a", &[("x", 1)])];
        let merged = merge_registered_projects(
            &groups,
            &strings(&["a", "archived"]),
            |cwd| cwd == "archived",
            |cwd| group(cwd, &[]),
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0], groups[0]);
    }

    #[test]
    fn 无需补入时借用原数组() {
        let groups = vec![group("a", &[])];
        let merged =
            merge_registered_projects(&groups, &strings(&["a"]), |_| false, |cwd| group(cwd, &[]));
        assert!(matches!(merged, Cow::Borrowed(_)));
        assert_eq!(merged.as_ptr(), groups.as_ptr());
    }

    #[test]
    fn 时间线跨项目按时间降序() {
        let groups = vec![
            group("p1", &[("a", 100), ("c", 300)]),
            group("p2", &[("b", 200)]),
        ];
        let entries = flatten_by_time(&groups);
        let actual: Vec<_> = entries
            .iter()
            .map(|entry| (entry.task.id.as_str(), entry.cwd))
            .collect();
        assert_eq!(actual, [("c", "p1"), ("b", "p2"), ("a", "p1")]);
    }

    #[test]
    fn 时间线空分组不产生条目() {
        let groups = vec![group("p1", &[]), group("p2", &[("a", 1)])];
        assert_eq!(flatten_by_time(&groups).len(), 1);
    }

    #[test]
    fn 时间线平局保持传入顺序() {
        let groups = vec![
            group("p1", &[("a", 100)]),
            group("p2", &[("b", 100), ("c", 100)]),
        ];
        let ids: Vec<_> = flatten_by_time(&groups)
            .iter()
            .map(|entry| entry.task.id.as_str())
            .collect();
        assert_eq!(ids, ["a", "b", "c"]);
    }

    #[test]
    fn 多标签重复且未标签沉底() {
        let mut groups = vec![group("a", &[]), group("b", &[]), group("c", &[])];
        groups[0].tags = strings(&["工作", "紧急"]);
        groups[1].tags = strings(&["工作"]);
        let tags = tag_projects(&groups);
        let result = build_tag_groups(&tagged(&groups, &tags), &[], &BTreeMap::new());
        assert_eq!(
            result
                .iter()
                .map(|item| item.tag.as_str())
                .collect::<Vec<_>>(),
            ["工作", "紧急", UNTAGGED_KEY]
        );
        assert_eq!(paths(&result[0].projects), ["a", "b"]);
        assert_eq!(paths(&result[1].projects), ["a"]);
        assert_eq!(paths(&result[2].projects), ["c"]);
    }

    #[test]
    fn 标签有记录按记录排其余按名称追加() {
        let mut groups = vec![group("a", &[]), group("b", &[]), group("c", &[])];
        groups[0].tags = strings(&["a"]);
        groups[1].tags = strings(&["b"]);
        groups[2].tags = strings(&["c"]);
        let tags = tag_projects(&groups);
        let result = build_tag_groups(
            &tagged(&groups, &tags),
            &strings(&["c", "b"]),
            &BTreeMap::new(),
        );
        assert_eq!(
            result
                .iter()
                .map(|item| item.tag.as_str())
                .collect::<Vec<_>>(),
            ["c", "b", "a"]
        );
    }

    #[test]
    fn 不同标签独立记忆项目顺序() {
        let mut groups = vec![group("a", &[]), group("b", &[])];
        groups[0].tags = strings(&["t1", "t2"]);
        groups[1].tags = strings(&["t1", "t2"]);
        let tags = tag_projects(&groups);
        let result = build_tag_groups(
            &tagged(&groups, &tags),
            &[],
            &BTreeMap::from([("t2".to_string(), strings(&["b", "a"]))]),
        );
        assert_eq!(paths(&result[0].projects), ["a", "b"]);
        assert_eq!(paths(&result[1].projects), ["b", "a"]);
    }

    #[test]
    fn 新加入标签项目置顶既有记忆不变() {
        let mut groups = vec![group("new", &[]), group("a", &[]), group("b", &[])];
        for group in &mut groups {
            group.tags = strings(&["t"]);
        }
        let tags = tag_projects(&groups);
        let result = build_tag_groups(
            &tagged(&groups, &tags),
            &[],
            &BTreeMap::from([("t".to_string(), strings(&["b", "a"]))]),
        );
        assert_eq!(paths(&result[0].projects), ["new", "b", "a"]);
    }

    #[test]
    fn 未标签组服从显式标签顺序() {
        let mut groups = vec![group("a", &[]), group("b", &[])];
        groups[0].tags = strings(&["named"]);
        let tags = tag_projects(&groups);
        let result = build_tag_groups(
            &tagged(&groups, &tags),
            &strings(&[UNTAGGED_KEY, "named"]),
            &BTreeMap::new(),
        );
        assert_eq!(
            result
                .iter()
                .map(|item| item.tag.as_str())
                .collect::<Vec<_>>(),
            [UNTAGGED_KEY, "named"]
        );
    }

    #[test]
    fn 重复项目路径后者覆盖并只出现一次() {
        let mut groups = vec![
            group("a", &[("first", 1)]),
            group("b", &[]),
            group("a", &[("last", 2)]),
        ];
        let result = order_projects(&groups, &strings(&["a"]), Unlisted::Last);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].tasks[0].id, "last");
        assert_eq!(result[1].cwd, "b");

        groups[0].tags = strings(&["t"]);
        groups[2].tags = strings(&["t"]);
        let tags_by_project = tag_projects(&groups);
        let tags = build_tag_groups(
            &tagged(&groups, &tags_by_project),
            &[],
            &BTreeMap::from([("t".to_string(), strings(&["a"]))]),
        );
        assert_eq!(tags[0].projects.len(), 1);
        assert_eq!(tags[0].projects[0].0.tasks[0].id, "last");
    }
}
