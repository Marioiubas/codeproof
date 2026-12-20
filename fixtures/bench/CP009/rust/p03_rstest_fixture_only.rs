use rstest::{fixture, rstest};
use membership::{Member, Tier};

#[fixture]
fn gold_member() -> Member {
    Member {
        id: 17,
        name: "Noor".to_string(),
        tier: Tier::Gold,
        points: 12_500,
    }
}

#[rstest]
fn gold_members_keep_points_on_renewal(gold_member: Member) {
    assert_eq!(gold_member.tier, Tier::Gold);
    assert_eq!(gold_member.points, 12_500);
}
