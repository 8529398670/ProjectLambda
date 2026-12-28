//! Drop boxes. What somebody puts in is sealed to the box, and whoever can read its doc opens it.

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

use super::store::{ Drop , Entry , remove_links_to };
use super::text::Kind;
use super::{ Links , read_uuid };
use crate::docs::{ self , Holder , read_bytes , read_limit };
use crate::encryption::{ BOX_GROWS , KEY_SIZE , Uuid , WRAPPED_KEY_SIZE , open_box_secret };
use crate::json::Json;
use crate::keeping::trusted_now;
use crate::lists::text::parse_time;
use crate::owner::read_box_key;
use crate::store::{ BOX_ENTRIES , BOXES , Tx , WriteTx };
use crate::wire::{ Access , Call , Failure , Input , Reach };

/// The largest entry before it is sealed, in bytes.
pub const ENTRY_SIZE: usize = 64 * 1024;

const USUAL_ENTRIES: u64 = 1000;
const MOST_ENTRIES: u64 = 100_000;

/// How many boxes one doc can have.
const MOST_BOXES: usize = 100;

pub( super ) fn no_box() -> Failure {
	Failure::not_found( "There is no such drop box, or it is closed." )
}

fn find( tx: &Tx , id: Uuid ) -> Result<Drop> {
	Ok( tx.get::<Drop>( BOXES , id.as_bytes() )?.ok_or_else( no_box )? )
}

fn size_of( entry: &Entry ) -> u64 {
	entry.sealed.len() as u64
}

impl Links {
	/// Makes a drop box for a doc. The browser chose its key and sealed it like that of a file.
	pub( super ) fn make_box( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let ( instance , id ) = ( self.instance( reach )? , read_uuid( input , "id" )? );
		let public = input.text( "public" )?;
		read_box_key( public ).ok_or_else( || Failure::bad_input( "public" , "This is no key." ) )?;
		let key = read_bytes( input , "key" )?;
		let now = trusted_now();
		let ends = input.optional_text( "ends" )?.map( |text| {
			let ends = parse_time( text ).filter( |ends| *ends > now );
			ends.ok_or_else( || {
				Failure::bad_input( "ends" , "ends must be a time that is to come." )
			})
		});
		let ends = ends.transpose()?;
		let most = input.optional_number( "most" )?.unwrap_or( USUAL_ENTRIES );
		if !( 1..=MOST_ENTRIES ).contains( &most ) {
			let problem = format!( "most can be 1 to {MOST_ENTRIES}." );
			return Err( Failure::bad_input( "most" , &problem ).into() );
		}
		let account_keys = self.people.account_keys( reach.account )?;
		self.check_space( public.len() )?;
		instance.database.update( |tx| {
			let _going = reach.ending.hold().ok_or_else( Failure::key_expired )?;
			let mut holder = Holder::named( tx , &instance , reach , input , Access::Write )?;
			holder.check_share( tx , reach.account )?;
			let is_plain = !holder.is_sealed();
			if key.len() != if is_plain { KEY_SIZE } else { WRAPPED_KEY_SIZE } {
				return Err( Failure::bad_input( "key" , "This is not the key of a box." ).into() );
			}
			let mut older_keys = 0;
			if !is_plain {
				holder.is_newest( tx , input , account_keys.as_ref() )?;
				older_keys = holder.attach( tx )?;
			}
			let all = tx.all::<Drop>( BOXES )?;
			let is_new = !all.iter().any( |( place , _ )| *place == id.as_bytes() );
			let place = ( holder.collection.id , holder.doc );
			let own = all.iter().filter( |( _ , one )| ( one.collection , one.doc ) == place ).count();
			if !is_new || own >= MOST_BOXES {
				let problem = "There is such a box already, or the doc has too many.";
				return Err( Failure::bad_input( "id" , problem ).into() );
			}
			let drop = Drop {
				collection: holder.collection.id ,
				doc: holder.doc ,
				by: reach.account ,
				made: now ,
				public: public.to_owned() ,
				key: URL_SAFE_NO_PAD.encode( &key ) ,
				is_plain ,
				older_keys ,
				ends ,
				most ,
				closed: None ,
			};
			self.people.take_storage( tx , reach.account , public.len() as u64 )?;
			tx.put( BOXES , id.as_bytes() , &drop )?;
			Ok( Json::object( [ ( "id" , id.into() ) ] ) )
		})
	}

	/// Gives the boxes of a doc, with what opens them.
	pub( super ) fn list_boxes( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let now = trusted_now();
		instance.database.view( |tx| {
			let holder = Holder::named( tx , &instance , reach , input , Access::Read )?;
			let mut items = Vec::new();
			for ( place , drop ) in tx.all::<Drop>( BOXES )? {
				if ( drop.collection , drop.doc ) != ( holder.collection.id , holder.doc ) {
					continue;
				}
				let id = Uuid::from_slice( &place )?;
				let key = if drop.is_plain {
					Some( ( "secret" , drop.key.as_str().into() ) )
				} else if holder.is_sealed() {
					Some( ( "key" , drop.key.as_str().into() ) )
				} else {
					// The doc was opened to the host since, and what belongs to it with that.
					let keys = holder.files_keys( tx , &instance , reach )?;
					let key = URL_SAFE_NO_PAD.decode( &drop.key )?;
					let found = keys
						.of( drop.older_keys )
						.and_then( |files| open_box_secret( files , drop.doc , id , &key ).ok() );
					found.map( |secret| ( "secret" , URL_SAFE_NO_PAD.encode( &secret[ .. ] ).into() ) )
				};
				let count = tx.places( BOX_ENTRIES , &place , None , usize::MAX )?.len() as u64;
				let parts = [
					( "id" , id.into() ) ,
					( "public" , drop.public.as_str().into() ) ,
					( "older_keys" , drop.older_keys.into() ) ,
					( "by" , drop.by.into() ) ,
					( "made" , drop.made.into() ) ,
					( "ends" , drop.ends.into() ) ,
					( "most" , drop.most.into() ) ,
					( "is_open" , drop.is_open( now ).into() ) ,
					( "count" , count.into() ) ,
				];
				items.push( Json::object( parts.into_iter().chain( key ) ) );
			}
			Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
		})
	}

	/// Closes a box. Nothing new comes in, and what is there stays.
	pub( super ) fn close_box( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( reach , id ) = ( call.reach()? , read_uuid( input , "box" )? );
		let instance = self.instance( reach )?;
		instance.database.update( |tx| {
			let _going = reach.ending.hold().ok_or_else( Failure::key_expired )?;
			let ( mut drop , holder ) = self.reached( tx , reach , id , Access::Read )?;
			if drop.by != reach.account {
				holder.check_share( tx , reach.account )?;
			}
			drop.closed = drop.closed.or( Some( trusted_now() ) );
			tx.put( BOXES , id.as_bytes() , &drop )?;
			remove_links_to( tx , &[ id ] )?;
			Ok( Json::object( [] ) )
		})
	}

	/// Puts something into a box. Whoever does it learns nothing about what else is in there.
	pub( super ) fn add_entry( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let id = match &reach.visit {
			Some( visit ) => visit.drop.filter( |_| visit.kind == Kind::Send ).ok_or_else( no_box )? ,
			None => read_uuid( input , "box" )? ,
		};
		let entry_id = read_uuid( input , "id" )?;
		let sealed = read_bytes( input , "sealed" )?;
		let most = ( ENTRY_SIZE + BOX_GROWS ) as u64;
		if sealed.len() as u64 > most {
			return Err( Failure::too_big( most , sealed.len() as u64 ).into() );
		}
		if sealed.len() <= BOX_GROWS {
			return Err( Failure::bad_input( "sealed" , "This is not something sealed." ).into() );
		}
		let now = trusted_now();
		let by = reach.visit.is_none().then_some( reach.account );
		let mut entry = Entry { at: now , by , sealed: URL_SAFE_NO_PAD.encode( sealed ) };
		self.check_space( entry.sealed.len() )?;
		instance.database.update( |tx| {
			// Later than that of every one that is saved, which is how triggers find it.
			entry.at = trusted_now();
			let _going = reach.ending.hold().ok_or_else( Failure::key_expired )?;
			let drop = find( tx , id )?;
			let place = ( drop.collection , drop.doc );
			let all = instance.collections.all();
			let is_here = reach.visit.is_some()
				|| all.iter().any( |one| {
					one.id == drop.collection && reach.collections.contains_key( &one.name )
				});
			if !is_here
				|| !drop.is_open( now )
				|| !docs::is_shared_by( tx , &instance , place , drop.by )?
			{
				return Err( no_box().into() );
			}
			let there = tx.places( BOX_ENTRIES , id.as_bytes() , None , usize::MAX )?;
			let place = [ id.as_bytes() , entry_id.as_bytes() ].concat();
			if there.contains( &place ) {
				let problem = "There is such an entry already.";
				return Err( Failure::bad_input( "id" , problem ).into() );
			}
			// The space is that of whoever made the box. How much they have is not for the sender.
			let full = || Failure::not_allowed( "Nothing more fits into this drop box." );
			if there.len() as u64 >= drop.most {
				return Err( full().into() );
			}
			self.people.take_storage( tx , drop.by , size_of( &entry ) ).map_err( |error| {
				if error.downcast_ref::<Failure>().is_some() { full().into() } else { error }
			})?;
			tx.put( BOX_ENTRIES , &place , &entry )?;
			Ok( Json::object( [ ( "id" , entry_id.into() ) ] ) )
		})
	}

	/// Gives what is in a box, in the order of the IDs, to everybody who can read its doc.
	pub( super ) fn list_entries( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( reach , id ) = ( call.reach()? , read_uuid( input , "box" )? );
		let ( instance , limit ) = ( self.instance( reach )? , read_limit( input )? );
		let after =
			input.value( "after" ).is_some().then( || read_uuid( input , "after" ) ).transpose()?;
		instance.database.view( |tx| {
			self.reached( tx , reach , id , Access::Read )?;
			let mut after = after.map( |after| [ id.as_bytes() , after.as_bytes() ].concat() );
			let ( mut items , mut size , mut last ) = ( Vec::new() , 0 , None );
			let mut is_end = false;
			// One after the other, because strangers decide how big they are.
			while items.len() < limit && size < MOST_AT_ONCE {
				let found =
					tx.list::<Entry>( BOX_ENTRIES , id.as_bytes() , after.as_deref() , 1 )?;
				let Some( ( place , entry ) ) = found.into_iter().next() else {
					is_end = true;
					break;
				};
				size += size_of( &entry );
				let entry_id = Uuid::from_slice( &place[ 16.. ] )?;
				let shown = Json::object( [
					( "id" , entry_id.into() ) ,
					( "at" , entry.at.into() ) ,
					( "by" , entry.by.into() ) ,
					( "sealed" , entry.sealed.into() ) ,
				]);
				call.hold( &shown , size_of_shown( &shown ) )?;
				items.push( shown );
				last = Some( entry_id );
				after = Some( place );
			}
			let next = last.filter( |_| !is_end );
			Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ] ) )
		})
	}

	/// Deletes entries for good. That takes the right to change the doc.
	pub( super ) fn delete_entries( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( reach , id ) = ( call.reach()? , read_uuid( input , "box" )? );
		let instance = self.instance( reach )?;
		let wrong = |_| Failure::bad_input( "ids" , "ids must be a list of UUIDs." );
		let ids = input.optional_texts( "ids" )?.unwrap_or_default();
		let ids = ids.iter().map( |one| one.parse::<Uuid>() ).collect::<Result<Vec<_> , _>>();
		let ids = ids.map_err( wrong )?;
		instance.database.update( |tx: &WriteTx| {
			let _going = reach.ending.hold().ok_or_else( Failure::key_expired )?;
			self.reached( tx , reach , id , Access::Write )?;
			for one in &ids {
				tx.delete( BOX_ENTRIES , &[ id.as_bytes() , one.as_bytes() ].concat() )?;
			}
			Ok( Json::object( [] ) )
		})
	}

	/// Finds a box whose doc the caller can use like this.
	fn reached( &self , tx: &Tx , reach: &Reach , id: Uuid , want: Access ) -> Result<( Drop , Holder )> {
		let ( instance , drop ) = ( self.instance( reach )? , find( tx , id )? );
		let place = ( drop.collection , drop.doc );
		let holder = Holder::of( tx , &instance , reach , place , want )?;
		Ok( ( drop , holder.ok_or_else( no_box )? ) )
	}
}

/// How much of a box one answer has at most, in bytes.
const MOST_AT_ONCE: u64 = 2 * 1024 * 1024;

fn size_of_shown( shown: &Json ) -> u64 {
	shown.to_string().len() as u64
}

/// When a box ends, for the shell of a visitor.
pub( crate ) fn show_open( tx: &Tx , id: Uuid ) -> Result<( String , Option<Timestamp> )> {
	let drop = find( tx , id )?;
	Ok( ( drop.public , drop.ends ) )
}
