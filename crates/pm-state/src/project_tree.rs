//! 项目启动器紧凑多级目录树构建模块（纯 Rust，零 UI/Win32 依赖）。
//!
//! 层级模型：公共工作区目录 (Workspace) -> 项目根目录 (Project) -> 多服务子模块目录 (Submodule) -> 服务叶子 (Service)
//! 核心规则：
//! 1. 自动按磁盘公共路径聚合跨仓项目（如 `D:\cd-work`、`D:\sxt-work\smt-web`）
//! 2. 单盘符顶层自动解包，避免全部项目套在单个 `D:\` 节点下
//! 3. 单子目录链自动压缩合并，不制造无意义空层
//! 4. 单服务且无嵌套子项目的节点直出为服务叶子行，保留相对父目录前缀（如 `ydjg-service / backend`）
//! 5. 多服务项目内仅当某子模块父目录汇聚 >= 2 个服务时才建可折叠子目录，单服务子模块带路径前缀直出

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use pm_core::ProjectItemVO;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectTreeNodeKind {
    Workspace,
    Project,
    Submodule,
    Service,
}

#[derive(Debug, Clone, Default)]
pub struct ProjectTreeStats {
    pub total: usize,
    pub active: usize,
    pub running: usize,
    pub starting: usize,
    pub inactive: usize,
    pub has_fav: bool,
    pub stack_tag: String,
}

#[derive(Debug, Clone)]
pub struct ProjectTreeNode {
    pub id: String,
    pub kind: ProjectTreeNodeKind,
    pub name: String,
    pub path_prefix: String,
    pub dir_path: String,
    pub root_dir: String,
    pub item: Option<ProjectItemVO>,
    pub children: Vec<ProjectTreeNode>,
    pub item_ids: Vec<String>,
    pub idle_ids: Vec<String>,
    pub active_ids: Vec<String>,
    pub stats: ProjectTreeStats,
}

#[derive(Debug, Clone, Default)]
pub struct ProjectTreeBuilt {
    pub roots: Vec<ProjectTreeNode>,
    pub all_folder_ids: Vec<String>,
}

impl ProjectTreeBuilt {
    pub fn find_node(&self, id: &str) -> Option<&ProjectTreeNode> {
        fn walk<'a>(nodes: &'a [ProjectTreeNode], target: &str) -> Option<&'a ProjectTreeNode> {
            for n in nodes {
                if n.id == target {
                    return Some(n);
                }
                if let Some(hit) = walk(&n.children, target) {
                    return Some(hit);
                }
            }
            None
        }
        walk(&self.roots, id)
    }
}

fn is_drive_segment(seg: &str) -> bool {
    if seg == "/" {
        return true;
    }
    let b = seg.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn is_windows_drive_root(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}

pub fn normalize_dir_path(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if s.starts_with(r"\\") || s.starts_with("//") {
        let cleaned = s.replace('/', r"\");
        let trimmed = cleaned.trim_end_matches('\\');
        return if trimmed.is_empty() {
            s.to_owned()
        } else {
            trimmed.to_owned()
        };
    }
    let is_slash_drive = s.len() >= 3
        && s.as_bytes()[0] == b'/'
        && s.as_bytes()[1].is_ascii_alphabetic()
        && s.as_bytes()[2] == b':';
    if s.starts_with('/') && !is_slash_drive {
        let mut out = String::with_capacity(s.len());
        let mut prev_slash = false;
        for ch in s.chars() {
            if ch == '/' {
                if !prev_slash {
                    out.push('/');
                }
                prev_slash = true;
            } else {
                out.push(ch);
                prev_slash = false;
            }
        }
        let trimmed = out.trim_end_matches('/');
        return if trimmed.is_empty() {
            "/".to_owned()
        } else {
            trimmed.to_owned()
        };
    }

    let replaced = s.replace('/', r"\");
    let mut win = String::with_capacity(replaced.len());
    let mut prev_bs = false;
    for ch in replaced.chars() {
        if ch == '\\' {
            if !prev_bs {
                win.push('\\');
            }
            prev_bs = true;
        } else {
            win.push(ch);
            prev_bs = false;
        }
    }
    if is_windows_drive_root(&win) {
        return win;
    }
    let trimmed = win.trim_end_matches('\\');
    if is_drive_segment(trimmed) {
        return format!(r"{trimmed}\");
    }
    trimmed.to_owned()
}

pub fn split_path_segments(raw: &str) -> Vec<String> {
    let norm = normalize_dir_path(raw);
    if norm.is_empty() {
        return vec!["default".to_owned()];
    }
    if let Some(rest_raw) = norm.strip_prefix(r"\\") {
        let rest: Vec<&str> = rest_raw.split('\\').filter(|p| !p.is_empty()).collect();
        if rest.len() >= 2 {
            let mut out = Vec::with_capacity(rest.len() - 1);
            out.push(format!(r"\\{}\{}", rest[0], rest[1]));
            for part in &rest[2..] {
                out.push((*part).to_owned());
            }
            return out;
        }
        return vec![norm];
    }
    if norm.starts_with('/') {
        let mut out = vec!["/".to_owned()];
        for part in norm.split('/').filter(|p| !p.is_empty()) {
            out.push(part.to_owned());
        }
        return out;
    }
    let parts: Vec<String> = norm
        .split('\\')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    if parts.is_empty() {
        vec!["default".to_owned()]
    } else {
        parts
    }
}

pub fn join_path_segments(segs: &[String]) -> String {
    if segs.is_empty() {
        return String::new();
    }
    if segs[0] == "/" {
        if segs.len() == 1 {
            "/".to_owned()
        } else {
            format!("/{}", segs[1..].join("/"))
        }
    } else if is_drive_segment(&segs[0]) {
        if segs.len() == 1 {
            format!(r"{}\", segs[0])
        } else {
            segs.join(r"\")
        }
    } else {
        segs.join(r"\")
    }
}

fn get_folder_base_name(path_str: &str) -> String {
    let segs = split_path_segments(path_str);
    segs.last()
        .cloned()
        .unwrap_or_else(|| path_str.to_owned())
}

fn relative_sub_segments(root_dir: &str, work_dir: &str) -> Vec<String> {
    let root_segs = split_path_segments(root_dir);
    let work_segs = split_path_segments(work_dir);
    if work_segs.len() <= root_segs.len() {
        return Vec::new();
    }
    for i in 0..root_segs.len() {
        if !root_segs[i].eq_ignore_ascii_case(&work_segs[i]) {
            return Vec::new();
        }
    }
    work_segs[root_segs.len()..].to_vec()
}

fn get_sub_module_parent_segments(item: &ProjectItemVO, root_dir: &str) -> Vec<String> {
    let sub_raw = item
        .sub_module
        .trim()
        .replace('\\', "/")
        .trim_matches('/')
        .to_owned();
    if !sub_raw.is_empty() {
        let parts: Vec<String> = sub_raw
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        return if parts.len() >= 2 {
            parts[..parts.len() - 1].to_vec()
        } else {
            Vec::new()
        };
    }
    if !item.work_dir.trim().is_empty() {
        let rel = relative_sub_segments(root_dir, &item.work_dir);
        return if rel.len() >= 2 {
            rel[..rel.len() - 1].to_vec()
        } else {
            Vec::new()
        };
    }
    Vec::new()
}

fn join_display_prefix(a: &str, b: &str) -> String {
    let left = a.trim();
    let right = b.trim();
    if left.is_empty() {
        return right.to_owned();
    }
    if right.is_empty() {
        return left.to_owned();
    }
    if left.ends_with('\\') || left.ends_with('/') {
        format!("{left}{right}")
    } else {
        format!("{left} / {right}")
    }
}

fn compute_leaf_prefix(rel_dir_segs: &[String], service_name: &str) -> String {
    let clean_segs: Vec<&str> = rel_dir_segs
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    if clean_segs.is_empty() {
        return String::new();
    }
    let last = clean_segs[clean_segs.len() - 1];
    let svc = service_name.trim();
    // 末级目录名与服务名一致（如 ydjg-service/backend + 服务名 backend），前缀仅保留上层 ydjg-service
    if !svc.is_empty() && last.eq_ignore_ascii_case(svc) {
        clean_segs[..clean_segs.len() - 1].join(" / ")
    } else {
        clean_segs.join(" / ")
    }
}

fn is_item_active(item: &ProjectItemVO) -> bool {
    matches!(
        item.runtime.state.as_str(),
        "RUNNING" | "STARTING" | "INSTALLING"
    )
}

fn make_service_leaf(item: ProjectItemVO, path_prefix: String, root_dir: &str) -> ProjectTreeNode {
    let dir_raw = if item.work_dir.trim().is_empty() {
        root_dir
    } else {
        &item.work_dir
    };
    let dir_path = normalize_dir_path(dir_raw);
    let id = format!("svc:{}", item.id);
    let name = item.name.clone();
    ProjectTreeNode {
        id,
        kind: ProjectTreeNodeKind::Service,
        name,
        path_prefix,
        dir_path,
        root_dir: root_dir.to_owned(),
        item: Some(item),
        children: Vec::new(),
        item_ids: Vec::new(),
        idle_ids: Vec::new(),
        active_ids: Vec::new(),
        stats: ProjectTreeStats::default(),
    }
}

// ==================== 项目内多服务子模块树 ====================

struct SubTrieNode {
    seg: String,
    rel_segs: Vec<String>,
    children: Vec<SubTrieNode>,
    child_idx: HashMap<String, usize>,
    direct_items: Vec<ProjectItemVO>,
}

impl SubTrieNode {
    fn new(seg: String, rel_segs: Vec<String>) -> Self {
        Self {
            seg,
            rel_segs,
            children: Vec::new(),
            child_idx: HashMap::new(),
            direct_items: Vec::new(),
        }
    }
}

fn convert_sub_node(mut node: SubTrieNode, root_dir: &str) -> ProjectTreeNode {
    let mut label_segs = vec![node.seg.clone()];
    while node.direct_items.is_empty() && node.children.len() == 1 {
        node = node.children.remove(0);
        label_segs.push(node.seg.clone());
    }

    if node.direct_items.len() == 1 && node.children.is_empty() {
        let item = node.direct_items.remove(0);
        return make_service_leaf(item, label_segs.join(" / "), root_dir);
    }

    let mut sub_children = Vec::with_capacity(node.children.len() + node.direct_items.len());
    for ch in node.children {
        sub_children.push(convert_sub_node(ch, root_dir));
    }
    for it in node.direct_items {
        sub_children.push(make_service_leaf(it, String::new(), root_dir));
    }

    let mut full_segs = split_path_segments(root_dir);
    full_segs.extend(node.rel_segs);
    let dir_path = join_path_segments(&full_segs);
    ProjectTreeNode {
        id: format!("sub:{}", dir_path.to_ascii_lowercase()),
        kind: ProjectTreeNodeKind::Submodule,
        name: label_segs.join(" / "),
        path_prefix: String::new(),
        dir_path,
        root_dir: root_dir.to_owned(),
        item: None,
        children: sub_children,
        item_ids: Vec::new(),
        idle_ids: Vec::new(),
        active_ids: Vec::new(),
        stats: ProjectTreeStats::default(),
    }
}

fn build_sub_module_children(root_dir: &str, project_items: Vec<ProjectItemVO>) -> Vec<ProjectTreeNode> {
    let mut sub_root = SubTrieNode::new(String::new(), Vec::new());

    for item in project_items {
        let parent_segs = get_sub_module_parent_segments(&item, root_dir);
        if parent_segs.is_empty() {
            sub_root.direct_items.push(item);
            continue;
        }
        let mut cur = &mut sub_root;
        let mut acc = Vec::with_capacity(parent_segs.len());
        for seg in parent_segs {
            acc.push(seg.clone());
            let key = seg.to_ascii_lowercase();
            let next_i = if let Some(&idx) = cur.child_idx.get(&key) {
                idx
            } else {
                let idx = cur.children.len();
                cur.children.push(SubTrieNode::new(seg, acc.clone()));
                cur.child_idx.insert(key, idx);
                idx
            };
            cur = &mut cur.children[next_i];
        }
        cur.direct_items.push(item);
    }

    let mut out = Vec::with_capacity(sub_root.children.len() + sub_root.direct_items.len());
    for ch in sub_root.children {
        out.push(convert_sub_node(ch, root_dir));
    }
    for it in sub_root.direct_items {
        out.push(make_service_leaf(it, String::new(), root_dir));
    }
    out
}

// ==================== 工作区前缀树构建 ====================

struct RootProjectGroup {
    root_dir: String,
    norm_root: String,
    segs: Vec<String>,
    items: Vec<ProjectItemVO>,
}

struct TrieNode {
    seg: String,
    segs: Vec<String>,
    is_project: bool,
    project_group: Option<RootProjectGroup>,
    children: Vec<TrieNode>,
    child_idx: HashMap<String, usize>,
}

impl TrieNode {
    fn new(seg: String, segs: Vec<String>) -> Self {
        Self {
            seg,
            segs,
            is_project: false,
            project_group: None,
            children: Vec::new(),
            child_idx: HashMap::new(),
        }
    }
}

fn convert_trie_node(
    mut node: TrieNode,
    is_top_level: bool,
    mut inherited_display_segs: Vec<String>,
) -> ProjectTreeNode {
    // 3a. 纯工作区节点且仅有一个子节点时向下压缩链
    if !node.is_project && node.children.len() == 1 {
        inherited_display_segs.push(node.seg);
        let only = node.children.remove(0);
        return convert_trie_node(only, is_top_level, inherited_display_segs);
    }

    // 3b. 项目根节点
    if node.is_project
        && let Some(mut grp) = node.project_group.take()
    {
        let child_sub_projects: Vec<ProjectTreeNode> = node
            .children
            .into_iter()
            .map(|ch| convert_trie_node(ch, false, Vec::new()))
            .collect();

        // 单服务且无嵌套子项目：直接提升为服务叶子行
        if grp.items.len() == 1 && child_sub_projects.is_empty() {
            let only_item = grp.items.remove(0);
            let sub_parent_segs = get_sub_module_parent_segments(&only_item, &grp.root_dir);
            let mut rel_segs = inherited_display_segs;
            rel_segs.push(node.seg);

            let prefix = if is_top_level {
                let parent_path = if rel_segs.len() > 1 {
                    join_path_segments(&rel_segs[..rel_segs.len() - 1])
                } else {
                    String::new()
                };
                let last_seg = rel_segs.last().map(String::as_str).unwrap_or("");
                if !sub_parent_segs.is_empty() {
                    join_display_prefix(&join_path_segments(&rel_segs), &sub_parent_segs.join(" / "))
                } else if !only_item.name.is_empty()
                    && last_seg.eq_ignore_ascii_case(&only_item.name)
                {
                    parent_path
                } else {
                    join_path_segments(&rel_segs)
                }
            } else if !sub_parent_segs.is_empty() {
                let mut combined = rel_segs;
                combined.extend(sub_parent_segs);
                combined.join(" / ")
            } else {
                compute_leaf_prefix(&rel_segs, &only_item.name)
            };

            return make_service_leaf(only_item, prefix, &grp.root_dir);
        }

        // 多服务项目（或下挂嵌套子项目的项目根）
        let internal_children = build_sub_module_children(&grp.root_dir, grp.items);
        let mut all_children = child_sub_projects;
        all_children.extend(internal_children);
        let display_name = if is_top_level || inherited_display_segs.is_empty() {
            node.seg
        } else {
            inherited_display_segs.push(node.seg);
            inherited_display_segs.join(" / ")
        };

        return ProjectTreeNode {
            id: format!("prj:{}", grp.norm_root.to_ascii_lowercase()),
            kind: ProjectTreeNodeKind::Project,
            name: display_name,
            path_prefix: String::new(),
            dir_path: grp.norm_root,
            root_dir: grp.root_dir,
            item: None,
            children: all_children,
            item_ids: Vec::new(),
            idle_ids: Vec::new(),
            active_ids: Vec::new(),
            stats: ProjectTreeStats::default(),
        };
    }

    // 3c. 多分支工作区目录节点（如 D:\cd-work、D:\sxt-work、smt-web）
    inherited_display_segs.push(node.seg);
    let display_name = if inherited_display_segs
        .first()
        .is_some_and(|s| is_drive_segment(s))
    {
        join_path_segments(&inherited_display_segs)
    } else {
        inherited_display_segs.join(" / ")
    };
    let dir_path = join_path_segments(&node.segs);
    let children = node
        .children
        .into_iter()
        .map(|ch| convert_trie_node(ch, false, Vec::new()))
        .collect();

    ProjectTreeNode {
        id: format!("ws:{}", dir_path.to_ascii_lowercase()),
        kind: ProjectTreeNodeKind::Workspace,
        name: display_name,
        path_prefix: String::new(),
        dir_path,
        root_dir: String::new(),
        item: None,
        children,
        item_ids: Vec::new(),
        idle_ids: Vec::new(),
        active_ids: Vec::new(),
        stats: ProjectTreeStats::default(),
    }
}

fn compact_lang_label(raw: &str) -> String {
    let low = raw.trim().to_ascii_lowercase();
    if low.contains("node") || low.contains("typescript") || low.contains("javascript") {
        "Node/TS".to_owned()
    } else if low.contains(".net") || low.contains("c#") {
        ".NET".to_owned()
    } else if low == "java" {
        "Java".to_owned()
    } else if low == "go" || low == "golang" {
        "Go".to_owned()
    } else if low == "rust" {
        "Rust".to_owned()
    } else if low == "python" {
        "Python".to_owned()
    } else {
        raw.trim().to_owned()
    }
}

fn compact_jdk_label(jdk_path: &str) -> String {
    let base = get_folder_base_name(jdk_path);
    let trimmed = base.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && !bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i >= bytes.len() {
        return trimmed.to_owned();
    }
    let rest = &trimmed[i..];
    if rest.starts_with("1.8") {
        return "JDK8".to_owned();
    }
    let end = rest
        .bytes()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if end > 0 {
        format!("JDK{}", &rest[..end])
    } else {
        trimmed.to_owned()
    }
}

fn compute_node_stats<'a>(items: impl Iterator<Item = &'a ProjectItemVO>) -> ProjectTreeStats {
    let mut stats = ProjectTreeStats::default();
    let mut langs: Vec<String> = Vec::new();
    let mut lang_seen: HashSet<String> = HashSet::new();
    let mut jdk_sample = String::new();

    for c in items {
        stats.total += 1;
        match c.runtime.state.as_str() {
            "RUNNING" => {
                stats.running += 1;
                stats.active += 1;
            }
            "STARTING" | "INSTALLING" => {
                stats.starting += 1;
                stats.active += 1;
            }
            _ => {}
        }
        if c.favorite {
            stats.has_fav = true;
        }
        let lang = compact_lang_label(&c.language);
        if !lang.is_empty() && lang_seen.insert(lang.to_ascii_lowercase()) {
            langs.push(lang);
        }
        if jdk_sample.is_empty() && !c.runtime.effective_jdk.trim().is_empty() {
            jdk_sample = c.runtime.effective_jdk.clone();
        }
    }

    stats.inactive = stats.total.saturating_sub(stats.active);
    let jdk_short = if jdk_sample.is_empty() {
        String::new()
    } else {
        compact_jdk_label(&jdk_sample)
    };
    let mut stack_tag = langs.join(" · ");
    if !jdk_short.is_empty() && langs.len() == 1 && langs[0].eq_ignore_ascii_case("java") {
        stack_tag = format!("{stack_tag} · {jdk_short}");
    }
    stats.stack_tag = stack_tag;
    stats
}

/// 自然排序（大小写不敏感，连续数字按数值大小比较）
fn cmp_natural_ci(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (mut i, mut j) = (0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let i0 = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let j0 = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let na = &a[i0..i].trim_start_matches('0');
            let nb = &b[j0..j].trim_start_matches('0');
            let ord = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ca = ab[i].to_ascii_lowercase();
            let cb = bb[j].to_ascii_lowercase();
            if ca != cb {
                return ca.cmp(&cb);
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

fn collect_descendant_items<'a>(node: &'a ProjectTreeNode, out: &mut Vec<&'a ProjectItemVO>) {
    if let Some(it) = &node.item {
        out.push(it);
    }
    for ch in &node.children {
        collect_descendant_items(ch, out);
    }
}

fn finalize_nodes(nodes: &mut [ProjectTreeNode], all_folder_ids: &mut Vec<String>) {
    for n in nodes.iter_mut() {
        if n.kind == ProjectTreeNodeKind::Service {
            if let Some(it) = &n.item {
                n.item_ids = vec![it.id.clone()];
                if is_item_active(it) {
                    n.active_ids = vec![it.id.clone()];
                } else {
                    n.idle_ids = vec![it.id.clone()];
                }
                n.stats = compute_node_stats(std::iter::once(it));
            }
            continue;
        }

        finalize_nodes(&mut n.children, all_folder_ids);

        let (stats, item_ids, idle_ids, active_ids) = {
            let mut items_refs = Vec::new();
            collect_descendant_items(n, &mut items_refs);
            let stats = compute_node_stats(items_refs.iter().copied());
            let item_ids: Vec<String> = items_refs.iter().map(|it| it.id.clone()).collect();
            let idle_ids: Vec<String> = items_refs
                .iter()
                .filter(|it| !is_item_active(it))
                .map(|it| it.id.clone())
                .collect();
            let active_ids: Vec<String> = items_refs
                .iter()
                .filter(|it| is_item_active(it))
                .map(|it| it.id.clone())
                .collect();
            (stats, item_ids, idle_ids, active_ids)
        };
        n.stats = stats;
        n.item_ids = item_ids;
        n.idle_ids = idle_ids;
        n.active_ids = active_ids;
        all_folder_ids.push(n.id.clone());
    }

    // 稳定排序：目录先于叶子；叶子星标优先；同级自然序升序
    nodes.sort_by(|a, b| {
        let a_leaf = a.kind == ProjectTreeNodeKind::Service;
        let b_leaf = b.kind == ProjectTreeNodeKind::Service;
        if a_leaf != b_leaf {
            return if a_leaf { Ordering::Greater } else { Ordering::Less };
        }
        if a_leaf && b_leaf {
            let a_fav = a.item.as_ref().is_some_and(|i| i.favorite);
            let b_fav = b.item.as_ref().is_some_and(|i| i.favorite);
            if a_fav != b_fav {
                return if a_fav { Ordering::Less } else { Ordering::Greater };
            }
        }
        cmp_natural_ci(&a.name, &b.name)
    });
}

/// 根据筛选后的项目列表构建紧凑多级目录树
pub fn build_project_tree(items: &[ProjectItemVO]) -> ProjectTreeBuilt {
    if items.is_empty() {
        return ProjectTreeBuilt::default();
    }

    // 1. 按 root_dir 聚合项目根（保持插入顺序）
    let mut group_order: Vec<String> = Vec::new();
    let mut group_map: HashMap<String, RootProjectGroup> = HashMap::new();
    for item in items {
        let raw_root = if !item.root_dir.trim().is_empty() {
            item.root_dir.as_str()
        } else if !item.work_dir.trim().is_empty() {
            item.work_dir.as_str()
        } else {
            "default"
        };
        let norm_root = {
            let n = normalize_dir_path(raw_root);
            if n.is_empty() {
                raw_root.to_owned()
            } else {
                n
            }
        };
        let key = norm_root.to_ascii_lowercase();
        if let Some(grp) = group_map.get_mut(&key) {
            grp.items.push(item.clone());
        } else {
            let segs = split_path_segments(&norm_root);
            group_order.push(key.clone());
            group_map.insert(
                key,
                RootProjectGroup {
                    root_dir: raw_root.to_owned(),
                    norm_root,
                    segs,
                    items: vec![item.clone()],
                },
            );
        }
    }

    // 2. 构建工作区路径前缀树
    let mut trie_root = TrieNode::new(String::new(), Vec::new());
    for key in group_order {
        let Some(grp) = group_map.remove(&key) else {
            continue;
        };
        let segs_clone = grp.segs.clone();
        let mut cur = &mut trie_root;
        let mut acc = Vec::with_capacity(segs_clone.len());
        for seg in segs_clone {
            acc.push(seg.clone());
            let seg_key = seg.to_ascii_lowercase();
            let next_i = if let Some(&idx) = cur.child_idx.get(&seg_key) {
                idx
            } else {
                let idx = cur.children.len();
                cur.children.push(TrieNode::new(seg, acc.clone()));
                cur.child_idx.insert(seg_key, idx);
                idx
            };
            cur = &mut cur.children[next_i];
        }
        cur.is_project = true;
        cur.project_group = Some(grp);
    }

    // 4. 顶层单盘符解包（如全部项目都在 D:\ 下，直接将 D:\cd-work、D:\sxt-work 升为顶层）
    let mut raw_roots: Vec<ProjectTreeNode> = if trie_root.children.len() == 1
        && !trie_root.children[0].is_project
        && is_drive_segment(&trie_root.children[0].seg)
        && trie_root.children[0].children.len() > 1
    {
        let drive_node = trie_root.children.remove(0);
        let drive_seg = drive_node.seg;
        drive_node
            .children
            .into_iter()
            .map(|ch| convert_trie_node(ch, true, vec![drive_seg.clone()]))
            .collect()
    } else {
        trie_root
            .children
            .into_iter()
            .map(|ch| convert_trie_node(ch, true, Vec::new()))
            .collect()
    };

    // 5. 递归排序、上卷子树统计并收集全部可折叠目录 ID
    let mut all_folder_ids = Vec::new();
    finalize_nodes(&mut raw_roots, &mut all_folder_ids);

    ProjectTreeBuilt {
        roots: raw_roots,
        all_folder_ids,
    }
}
