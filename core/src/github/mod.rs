pub mod graphql;
pub mod notifications;
pub mod quota;
pub mod rest;

use reqwest::blocking::Client;

pub fn client() -> Client {
    Client::builder()
        .user_agent("pr-inbox-spike")
        .build()
        .expect("client builds")
}
