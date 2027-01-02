//! The same streams for always-on lambdas: what changes in collections, and what open pages send to
//! docs. A lambda hears only of what the host can read.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;

use super::tab::Tab;
use super::{ Listener , Live , MOST_PLACES , Place };
use crate::always::{ Running , only_always };
use crate::collections::{ Collection , Encryption };
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::people::Instance;
use crate::wire::{ Access , Beside , Call , Failure , Follows , Input , Kind , Reach , Registry , Verb };

/// How many streams one lambda can have open.
const MOST_STREAMS: usize = 12;

impl Live {
	pub( super ) fn register_for_lambdas( self: &Arc<Self> , registry: &mut Registry ) {
		type Run = fn( &Arc<Live> , &mut Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , Run ); 2 ] =
			[ ( "docs.watch" , Self::watch ) , ( "channels.listen" , Self::listen ) ];
		for ( name , run ) in verbs {
			let live = Arc::clone( self );
			let verb =
				Verb { name , callers: &[ Kind::Lambda ] , changes: false , before_setup: false };
			registry.add( verb , move |call , input| run( &live , call , input ) );
		}
	}

	/// Begins a stream that says which docs change, in some collections or in all that the lambda
	/// can read, after the positions in `after`, or from now on.
	fn watch( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( reach , instance , running ) = self.lambda_of( call )?;
		let after = match input.value( "after" ) {
			None | Some( Json::Null ) => None ,
			Some( Json::Object( after ) ) => Some( after ) ,
			Some( _ ) => {
				return Err( Failure::bad_input( "after" , "after must be an object." ).into() );
			}
		};
		let named = read_names( input , "collections" )?;
		let named = named.unwrap_or_else( || {
			let can_read = reach.collections.iter().filter( |( _ , can )| **can >= Access::Read );
			can_read.map( |( name , _ )| name.clone() ).collect()
		});
		// Before the positions, so that nothing in between is missed.
		let feed = instance.database.feed();
		let mut watched: BTreeMap<String , ( Arc<Collection> , String )> = BTreeMap::new();
		for name in named {
			if reach.collections.get( &name ).is_none_or( |can| *can < Access::Read ) {
				return Err( Failure::not_listed( &name ).into() );
			}
			let collection = instance.collections.find( &name );
			let collection = collection.ok_or_else( || {
				Failure::not_found( &format!( "There is no collection {name}." ) )
			})?;
			let position = match after.and_then( |after| after.get( &name ) ) {
				Some( Json::Text( known ) ) if !known.is_empty() => {
					self.docs.check_position( &reach , &collection , known )?;
					known.clone()
				}
				_ => self.docs.position_now( &reach , &collection )? ,
			};
			watched.insert( name , ( collection , position ) );
		}
		let mut tab = Tab::new( reach , instance , watched );
		tab.lambda = Some( running );
		self.follow( call , tab , feed )
	}

	/// Begins a stream with what open pages send to one or more docs of a collection.
	fn listen( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( reach , instance , running ) = self.lambda_of( call )?;
		let collection = input.text( "collection" )?;
		if instance
			.collections
			.find( collection )
			.is_some_and( |one| one.encryption == Encryption::EndToEnd )
		{
			let message = "What is sent to docs of an end-to-end collection is sealed.";
			return Err( Failure::not_allowed( message ).into() );
		}
		let docs = read_names( input , "docs" )?.ok_or_else( || {
			Failure::bad_input( "docs" , "docs must be a list of the IDs of docs." )
		})?;
		if docs.is_empty() || docs.len() > MOST_PLACES {
			let message = format!( "One stream can listen to 1 to {MOST_PLACES} docs." );
			return Err( Failure::bad_input( "docs" , &message ).into() );
		}
		let feed = instance.database.feed();
		let ( mut names , mut places ) = ( BTreeMap::new() , Vec::new() );
		for doc in docs {
			let asked = Input::from( Object::from( [
				( "collection".to_owned() , collection.into() ) ,
				( "doc".to_owned() , doc.as_str().into() ) ,
			]));
			let ( collection , id ) = self.docs.find_open( &reach , &instance , &asked )?;
			names.insert( id , doc );
			places.push( Place::Doc { collection , doc: id } );
		}
		let mut tab = Tab::new( reach , instance , BTreeMap::new() );
		( tab.lambda , tab.names ) = ( Some( running ) , names );
		for place in places {
			tab.join( &place , false );
		}
		self.follow( call , tab , feed )
	}

	fn lambda_of( &self , call: &Call ) -> Result<( Arc<Reach> , Arc<Instance> , Arc<Running> )> {
		let reach = call.caller.reach_arc().ok_or_else( Failure::key_expired )?;
		let run = reach.run.as_ref();
		let running = run.and_then( |run| run.always.as_ref() ).ok_or_else( only_always )?;
		if !call.can_follow {
			return Err( Failure::not_supported( "This cannot be part of a batch." ).into() );
		}
		let is_own =
			|tab: &&Arc<Tab>| tab.lambda.as_ref().is_some_and( |one| Arc::ptr_eq( one , running ) );
		if self.tabs().values().filter( is_own ).count() >= MOST_STREAMS {
			let message = format!( "A lambda can have {MOST_STREAMS} streams open at once." );
			return Err( Failure::not_allowed( &message ).into() );
		}
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		Ok( ( Arc::clone( reach ) , instance , Arc::clone( running ) ) )
	}

	fn follow(
		self: &Arc<Self> ,
		call: &mut Call ,
		tab: Tab ,
		feed: tokio::sync::watch::Receiver<()> ,
	) -> Result<Json> {
		let tab = Arc::new( tab );
		self.tabs().insert( tab.id , Arc::clone( &tab ) );
		let listener = Listener::new( Arc::clone( self ) , tab , feed , self.stopping.clone() );
		call.gives_beside = Some( Beside::Follow( Box::new( Follows::Tab( listener ) ) ) );
		Ok( Json::object( [] ) )
	}
}

/// The event with a message, if that is one that the host can read.
pub( super ) fn heard( tab: &Tab , place: Uuid , by: Uuid , message: &str ) -> Option<String> {
	let message = Json::parse( message.as_bytes() ).ok()?;
	let parts =
		[ ( "kind" , "message".into() ) , tab.name_of( place ) , ( "by" , by.into() ) , ( "message" , message ) ];
	Some( Json::object( parts ).to_string() )
}

/// Reads a list of texts, if it is there.
fn read_names( input: &Input , name: &str ) -> Result<Option<Vec<String>> , Failure> {
	let wrong = || Failure::bad_input( name , &format!( "{name} must be a list of names." ) );
	match input.value( name ) {
		None | Some( Json::Null ) => Ok( None ) ,
		Some( Json::List( all ) ) => {
			let names = all.iter().map( |one| match one {
				Json::Text( text ) => Ok( text.clone() ) ,
				_ => Err( wrong() ) ,
			});
			names.collect::<Result<Vec<_> , _>>().map( Some )
		}
		Some( _ ) => Err( wrong() ) ,
	}
}
