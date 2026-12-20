use treewalk::{walk_preorder, Tree};

#[test]
fn preorder_visits_parent_before_children() {
    let tree = Tree::from_edges(&[(1, 2), (1, 3), (2, 4)]);
    let mut seen = Vec::new();

    walk_preorder(&tree, 1, |node| seen.push(node.id()));

    assert_eq!(seen, vec![1, 2, 4, 3]);
}
