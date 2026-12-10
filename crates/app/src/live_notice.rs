//! Which followed channels crossed from offline to live between two good
//! refreshes.
//!
//! The follow refresh is the only liveness source the app has, so the edge
//! lives here instead of in the UI. Keeping it pure lets the tests cover the
//! launch case without a network.

use std::collections::BTreeSet;

/// Returns the logins that were not live at the last good refresh and are live
/// now, in login order, and stores this refresh as the new state.
///
/// `None` means no refresh has succeeded since launch: record the set and
/// report nothing, so channels that were already live then stay quiet. A
/// failed refresh never reaches this call, so it cannot count as a transition.
/// A login that leaves the followed list leaves the set too; if it comes back
/// while live, the next refresh reports it, which matches the list on screen.
pub fn newly_live(known: &mut Option<BTreeSet<String>>, live: BTreeSet<String>) -> Vec<String> {
    let Some(previous) = known.as_ref() else {
        *known = Some(live);
        return Vec::new();
    };
    let came_up = live.difference(previous).cloned().collect();
    *known = Some(live);
    came_up
}

#[cfg(test)]
mod tests {
    use super::newly_live;
    use std::collections::BTreeSet;

    fn live(logins: &[&str]) -> BTreeSet<String> {
        logins.iter().map(|login| login.to_string()).collect()
    }

    fn listed(logins: &[&str]) -> Vec<String> {
        logins.iter().map(|login| login.to_string()).collect()
    }

    #[test]
    fn the_first_refresh_records_channels_without_announcing_them() {
        let mut known = None;
        assert!(newly_live(&mut known, live(&["alpha", "beta"])).is_empty());
        assert_eq!(known, Some(live(&["alpha", "beta"])));
    }

    #[test]
    fn a_channel_that_comes_up_is_reported() {
        let mut known = Some(live(&["alpha"]));
        assert_eq!(
            newly_live(&mut known, live(&["alpha", "beta"])),
            listed(&["beta"])
        );
    }

    #[test]
    fn a_channel_that_stays_live_is_reported_once() {
        let mut known = Some(live(&["alpha"]));
        assert_eq!(
            newly_live(&mut known, live(&["alpha", "beta"])),
            listed(&["beta"])
        );
        assert!(newly_live(&mut known, live(&["alpha", "beta"])).is_empty());
        assert!(newly_live(&mut known, live(&["alpha", "beta"])).is_empty());
    }

    #[test]
    fn a_channel_that_goes_offline_and_returns_is_reported_again() {
        let mut known = Some(live(&["alpha", "beta"]));
        assert!(newly_live(&mut known, live(&["alpha"])).is_empty());
        assert_eq!(
            newly_live(&mut known, live(&["alpha", "beta"])),
            listed(&["beta"])
        );
    }

    #[test]
    fn several_channels_coming_up_are_reported_in_login_order() {
        let mut known = Some(live(&["zulu"]));
        assert_eq!(
            newly_live(&mut known, live(&["zulu", "mike", "bravo"])),
            listed(&["bravo", "mike"])
        );
    }

    #[test]
    fn a_channel_that_leaves_the_list_is_forgotten() {
        let mut known = Some(live(&["alpha", "beta"]));
        assert!(newly_live(&mut known, live(&["alpha"])).is_empty());
        assert_eq!(known, Some(live(&["alpha"])));
        assert_eq!(
            newly_live(&mut known, live(&["alpha", "beta"])),
            listed(&["beta"])
        );
    }

    #[test]
    fn an_empty_list_settles_without_a_report() {
        let mut known = Some(live(&["alpha"]));
        assert!(newly_live(&mut known, BTreeSet::new()).is_empty());
        assert_eq!(known, Some(BTreeSet::new()));
    }
}
