use std::collections::HashMap;

use crate::{Badge, ChatReplay, Error};

#[derive(Debug, Default)]
pub struct BadgeSet(HashMap<String, HashMap<String, BadgeImage>>);

#[derive(Debug, Clone)]
pub struct BadgeImage {
    pub url: String,
    pub title: String,
}

impl BadgeSet {
    pub fn fetch(login: &str) -> Result<Self, Error> {
        let body = serde_json::json!({
            "query": "query ChatBadges($login: String!) {
                badges { setID version title imageURL(size: DOUBLE) }
                user(login: $login) {
                    broadcastBadges { setID version title imageURL(size: DOUBLE) }
                }
            }",
            "variables": {"login": login},
        });
        Self::parse(&ChatReplay::new().post(&body.to_string())?)
    }

    pub fn get(&self, badge: &Badge) -> Option<&BadgeImage> {
        self.0.get(&badge.name)?.get(&badge.version)
    }

    fn parse(text: &str) -> Result<Self, Error> {
        let response: serde_json::Value = serde_json::from_str(text)?;
        let data = &response["data"];
        let global = data["badges"]
            .as_array()
            .ok_or_else(|| Error::Twitch("Twitch omitted the badge list".into()))?;
        let channel = data["user"]["broadcastBadges"].as_array();
        let mut set = Self::default();
        // Channel artwork overrides the global image for the same set and version.
        for row in global.iter().chain(channel.into_iter().flatten()) {
            let (Some(name), Some(version), Some(url)) = (
                row["setID"].as_str(),
                row["version"].as_str(),
                row["imageURL"].as_str(),
            ) else {
                continue;
            };
            if !url.starts_with("https://static-cdn.jtvnw.net/badges/v1/") {
                continue;
            }
            let image = BadgeImage {
                url: url.to_owned(),
                title: row["title"].as_str().unwrap_or(name).to_owned(),
            };
            set.0
                .entry(name.to_owned())
                .or_default()
                .insert(version.to_owned(), image);
        }
        Ok(set)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_artwork_overrides_only_the_matching_version() {
        let set = BadgeSet::parse(r#"{"data":{
            "badges":[
                {"setID":"subscriber","version":"3","title":"3-Month Subscriber","imageURL":"https://static-cdn.jtvnw.net/badges/v1/e8984705-d091-4e54-8241-e53b30a84b0e/2"},
                {"setID":"subscriber","version":"2","title":"2-Month Subscriber","imageURL":"https://static-cdn.jtvnw.net/badges/v1/25a03e36-2bb2-4625-bd37-d6d9d406238d/2"}
            ],
            "user":{"broadcastBadges":[
                {"setID":"subscriber","version":"3","title":"3-Month Subscriber","imageURL":"https://static-cdn.jtvnw.net/badges/v1/ac43fbe4-5f13-4d1d-bb29-d3b93dbf04f8/2"},
                {"setID":"subscriber","version":"2","imageURL":"https://example.org/2"}
            ]}
        }}"#).unwrap();
        let sub = |version: &str| Badge {
            name: "subscriber".into(),
            version: version.into(),
        };
        assert!(
            set.get(&sub("3"))
                .unwrap()
                .url
                .ends_with("ac43fbe4-5f13-4d1d-bb29-d3b93dbf04f8/2")
        );
        assert_eq!(set.get(&sub("2")).unwrap().title, "2-Month Subscriber");
        assert!(set.get(&sub("12")).is_none());
        assert!(BadgeSet::parse(r#"{"errors":[]}"#).is_err());
    }
}
