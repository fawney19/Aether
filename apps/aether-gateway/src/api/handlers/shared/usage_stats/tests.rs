use super::sample_interval_timeline;

#[test]
fn interval_timeline_sampling_preserves_budget_order_and_boundaries() {
    for count in 0..128 {
        for limit in 0..=130 {
            let points = sample_interval_timeline((0..count).collect(), limit);
            assert_eq!(points.len(), count.min(limit));
            assert!(points.windows(2).all(|pair| pair[0] < pair[1]));
            if let Some(last) = points.last() {
                assert_eq!(*last, count - 1);
            }
            if points.len() > 1 {
                assert_eq!(points[0], 0);
                let gaps = points.windows(2).map(|pair| pair[1] - pair[0]);
                assert!(gaps.clone().max().unwrap() - gaps.min().unwrap() <= 1);
            }
        }
    }
}
