//! Links for people who have no account: view links, which show the docs of one list, and send
//! links, which take something into a drop box. A link counts as an account of its own that has
//! no right but the one it was made for, so what does not know of links gives it nothing.

mod boxes;
mod making;
mod store;
pub mod text;
mod visits;

pub( crate ) use boxes::show_open;
pub( crate ) use making::{ keys_for , waiting };
pub( crate ) use store::{
	Found , Shown , copy_some , end_over , entries_in , entries_since , forget_account , has_over ,
	remove_boxes , size_of , take_in , view_of , views_of ,
};
pub( crate ) use visits::{ Counts , Visit };

use std::sync::Arc;

use anyhow::Result;

use crate::disk::{ Space , Stage };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::people::{ Instance , People };
use crate::wire::{ Call , Failure , Input , Kind , Reach , Registry , Verb };

/// The `links.*`, `boxes.*` and `entries.*` verbs of pages.
pub struct Links {
	people: Arc<People> ,
	space: Space ,
}

impl Links {
	#[ must_use ]
	pub fn new( people: Arc<People> , space: Space ) -> Arc<Self> {
		Arc::new( Self { people , space } )
	}

	/// Adds the verbs of this module.
	pub fn register( self: Arc<Self> , registry: &mut Registry ) {
		const PAGE: &[ Kind ] = &[ Kind::Page ];
		const EITHER: &[ Kind ] = &[ Kind::Page , Kind::Visitor ];
		type Run = fn( &Links , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , _ , Run ); 10 ] = [
			( "links.make" , PAGE , true , Self::make ) ,
			( "links.list" , PAGE , false , Self::list ) ,
			( "links.stop" , PAGE , true , Self::stop ) ,
			( "links.keys" , PAGE , true , Self::add_keys ) ,
			( "boxes.make" , PAGE , true , Self::make_box ) ,
			( "boxes.list" , PAGE , false , Self::list_boxes ) ,
			( "boxes.close" , PAGE , true , Self::close_box ) ,
			( "entries.add" , EITHER , true , Self::add_entry ) ,
			( "entries.list" , PAGE , false , Self::list_entries ) ,
			( "entries.delete" , PAGE , true , Self::delete_entries ) ,
		];
		for ( name , callers , changes , run ) in verbs {
			let links = Arc::clone( &self );
			let verb = Verb { name , callers , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &links , call , input ) );
		}
	}

	fn instance( &self , reach: &Reach ) -> Result<Arc<Instance> , Failure> {
		self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )
	}

	/// Checks that there is room on the disk for this much more.
	fn check_space( &self , size: usize ) -> Result<()> {
		let room = self.space.left_in( Stage::OnlyDocs )?;
		room.checked_sub( size as u64 ).ok_or_else( Failure::out_of_space )?;
		Ok( () )
	}
}

fn read_uuid( input: &Input , name: &str ) -> Result<Uuid , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be a UUID in lowercase." ) );
	input.text( name )?.parse().map_err( wrong )
}

fn no_link() -> Failure {
	Failure::not_found( "There is no such link." )
}
