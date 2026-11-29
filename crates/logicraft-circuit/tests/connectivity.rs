use logicraft_circuit::connections::NetGroups;
use proptest::prelude::*;

const POINTS: usize = 12;

fn reachability(edges: &[(usize, usize)]) -> [[bool; POINTS]; POINTS] {
    let mut reachable = [[false; POINTS]; POINTS];
    for (vertex, row) in reachable.iter_mut().enumerate() {
        row[vertex] = true;
    }
    for &(left, right) in edges {
        reachable[left][right] = true;
        reachable[right][left] = true;
    }
    // Transitive closure over the adjacency matrix, independent of union roots.
    for via in 0..POINTS {
        let onward = reachable[via];
        for row in &mut reachable {
            if row[via] {
                for (direct, indirect) in row.iter_mut().zip(onward) {
                    *direct |= indirect;
                }
            }
        }
    }
    reachable
}

proptest! {
    #[test]
    fn digital_and_analog_join_policies_preserve_the_same_connected_components(
        edges in prop::collection::vec((0..POINTS, 0..POINTS), 0..40),
    ) {
        let mut digital = NetGroups::new(POINTS);
        let mut analog = NetGroups::new(POINTS);
        for &(from, to) in &edges {
            let destination = digital.root(to);
            digital.join_into(from, to);
            prop_assert_eq!(digital.root(from), destination);
        }
        for &(left, right) in edges.iter().rev() {
            analog.join_lowest(right, left);
        }
        for (point, reach) in reachability(&edges).into_iter().enumerate() {
            let root = digital.root(point);
            prop_assert_eq!(analog.root(point), reach.iter().position(|&linked| linked).unwrap());
            for (other, linked) in reach.into_iter().enumerate() {
                prop_assert_eq!(digital.root(other) == root, linked);
            }
        }
    }
}
