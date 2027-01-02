//! ProjectLambda's host: the parts every app shares, so that an app is only its
//! pages and lambdas. `main.rs` puts these together.

pub mod actions;
pub mod activity;
pub mod alerts;
pub mod always;
pub mod api_keys;
pub mod apps;
pub mod asking;
pub mod attached;
pub mod backup;
pub mod carry;
pub mod check;
pub mod clients;
pub mod collections;
pub mod config;
pub mod connection;
pub mod control;
pub mod curl;
pub mod disk;
pub mod docs;
pub mod encryption;
pub mod export;
pub mod far;
pub mod hooks;
pub mod indexes;
pub mod jobs;
pub mod json;
pub mod keeping;
pub mod keys;
pub mod lambdas;
pub mod language;
pub mod links;
pub mod lists;
pub mod live;
pub mod locks;
pub mod log;
pub mod logs;
pub mod manage;
pub mod mcp;
pub mod names;
pub mod notes;
pub mod notices;
pub mod outside;
pub mod owner;
pub mod packed;
pub mod people;
pub mod pick;
pub mod pieces;
#[ cfg( feature = "portal" ) ]
pub mod portal;
pub mod query;
pub mod releases;
pub mod reports;
pub mod repos;
pub mod reseal;
pub mod restore;
pub mod retries;
pub mod room;
pub mod runner;
pub mod sandboxes;
pub mod schedules;
pub mod schema;
pub mod services;
pub mod sites;
pub mod store;
pub mod update;
pub mod usage;
pub mod web;
pub mod wire;
pub mod yaml;

/// The commit that this was built from. The scripts that build the host set it.
pub const COMMIT: &str = match option_env!( "HOST_COMMIT" ) {
	Some( commit ) => commit ,
	None => "unknown" ,
};
