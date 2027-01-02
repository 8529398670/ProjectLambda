//! Collections that only some lambdas write. Their docs belong to the collection, and a lambda that
//! the collection lists says who reads each of them. So the settings decide who writes, and nothing
//! that a person or a page does.

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::copies::Kept;
use super::read::{ read_limit , size_of };
use super::trash::{ Due , read_cursor , show_gone , write_cursor };
use super::write::{ Who as Whose , Writer };
use super::{ Docs , LONGEST_WAIT , Meta , check_id , doc_place };
use crate::attached;
use crate::collections::{ Collection , SeenBy };
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::keeping::{ after , trusted_now };
use crate::lists::text::{ Can , Kind , Who };
use crate::lists::{ self , Reader , Sight , Under };
use crate::people::Instance;
use crate::room::Asker;
use crate::store::{ COPIES , DOC_META , TO_DELETE , Tx , WriteTx };
use crate::wire::{ Failure , Input , Reach };

/// How many people and groups one doc can name.
const MOST_NAMED: usize = 500;

/// Who sends messages to everybody else who has a doc open.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Senders {
	/// Whoever can read it.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	readers: bool ,
	#[ serde( default , skip_serializing_if = "BTreeSet::is_empty" ) ]
	accounts: BTreeSet<Uuid> ,
	#[ serde( default , skip_serializing_if = "BTreeSet::is_empty" ) ]
	groups: BTreeSet<Uuid> ,
}

impl Senders {
	/// Whether an account that can read the doc is one of them.
	pub fn has( &self , sight: &Sight ) -> Result<bool> {
		if self.readers {
			return Ok( true );
		}
		for account in &self.accounts {
			if sight.is_own( *account )? {
				return Ok( true );
			}
		}
		for group in &self.groups {
			if sight.in_list( *group )?.is_some() {
				return Ok( true );
			}
		}
		Ok( false )
	}
}

/// Who a lambda asks for.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub( super ) enum Asked {
	Nobody ,
	/// Everybody in the instance for reading, and everybody who reads for sending.
	All ,
	/// Whoever started the call.
	Maker ,
	/// The UUIDs of people, and the UUIDs or names of groups.
	These( Vec<String> ) ,
}

impl Asked {
	/// Reads who sees a doc, or with `is_sending` who sends messages.
	pub fn read( input: &Input , name: &str , is_sending: bool ) -> Result<Option<Self> , Failure> {
		let words = if is_sending { "nobody, readers" } else { "nobody, maker, everyone" };
		let wrong = || Failure::bad_input( name , &format!( "{name} must be {words} or a list." ) );
		Ok( Some( match input.value( name ) {
			None | Some( Json::Null ) => return Ok( None ) ,
			Some( Json::Text( word ) ) => match ( word.as_str() , is_sending ) {
				( "nobody" , _ ) => Self::Nobody ,
				( "readers" , true ) | ( "everyone" , false ) => Self::All ,
				( "maker" , false ) => Self::Maker ,
				_ => return Err( wrong() ) ,
			} ,
			Some( Json::List( all ) ) => {
				if all.len() > MOST_NAMED {
					let problem = format!( "{name} can have {MOST_NAMED} at most." );
					return Err( Failure::bad_input( name , &problem ) );
				}
				let text = |one: &Json| match one {
					Json::Text( text ) => Ok( text.clone() ) ,
					_ => Err( wrong() ) ,
				};
				Self::These( all.iter().map( text ).collect::<Result<_ , _>>()? )
			}
			Some( _ ) => return Err( wrong() ) ,
		}))
	}
}

/// Fails if a call wants to change something in a collection that its lambda is not listed for.
pub( super ) fn check_writer( reach: &Reach , collection: &Collection ) -> Result<() , Failure> {
	if collection.is_written() && collection.standing( reach ) != collection.id {
		return Err( Failure::only_lambdas( &collection.name ) );
	}
	Ok( () )
}

/// Says what somebody who reads such a doc knows of it: the lambda that changed it last, and not
/// for whom it did that.
pub( super ) fn hide_people( shown: &mut Object , meta: &Meta , sight: &Sight ) -> Result<()> {
	for name in [ "owner" , "by" , "side" ] {
		shown.remove( name );
	}
	let can_send = meta.senders.as_ref().map_or( Ok( false ) , |senders| senders.has( sight ) )?;
	shown.insert( "through".to_owned() , meta.through.clone().into() );
	shown.insert( "can_send".to_owned() , can_send.into() );
	Ok( () )
}

impl Writer<'_> {
	/// Goes on as the one whose rights count in a collection. One batch can have several.
	pub fn enter( &mut self , collection: &Collection ) -> Result<()> {
		let Some( reach ) = self.reach else { return Ok( () ) };
		let account = collection.standing( reach );
		if account != self.account {
			( self.account , self.sight ) = ( account , Sight::new( self.tx , account ) );
		}
		Ok( check_writer( reach , collection )? )
	}

	/// Everybody that a lambda named, as they are in this instance.
	fn find_named( &self , field: &str , names: &[ String ] ) -> Result<BTreeSet<Who>> {
		let here: BTreeSet<Uuid> = self
			.docs
			.people
			.others_in( self.instance.id , false )?
			.into_iter()
			.map( |one| one.id )
			.collect();
		let groups = lists::made_groups( self.tx )?;
		let mut found = BTreeSet::new();
		for name in names {
			let id = name.parse::<Uuid>().ok();
			if let Some( account ) = id.filter( |id| here.contains( id ) ) {
				found.insert( Who::Account( account ) );
				continue;
			}
			let is_it = |( group , called ): &&( Uuid , String )| {
				id.map_or_else( || called == name , |id| id == *group )
			};
			let mut fits = groups.iter().filter( is_it );
			match ( fits.next() , fits.next() ) {
				( Some( ( group , _ ) ) , None ) => found.insert( Who::Group( *group ) ) ,
				_ => {
					let problem =
						format!( "There is nobody and no single group called {name:?}." );
					return Err( Failure::bad_input( field , &problem ).into() );
				}
			};
		}
		Ok( found )
	}

	/// The list for a doc that these can read, as a lambda says it or else the settings.
	pub fn place_written(
		&self ,
		collection: &Collection ,
		asked: Option<&Asked> ,
	) -> Result<Option<Under>> {
		let usual = match ( asked , collection.sharing.seen_by ) {
			( Some( asked ) , _ ) => asked.clone() ,
			( None , SeenBy::Nobody ) => Asked::Nobody ,
			( None , SeenBy::Maker ) => Asked::Maker ,
			( None , SeenBy::Everyone ) => Asked::All ,
			( None , SeenBy::Group ) => {
				let group = collection.sharing.group.clone();
				let missing = || Failure::needs_group( "Say which group the doc is for." );
				Asked::These( vec![ group.ok_or_else( missing )? ] )
			}
		};
		let readers = match usual {
			Asked::Nobody => BTreeSet::new() ,
			Asked::Maker => {
				self.reach.map( |reach| Who::Account( reach.account ) ).into_iter().collect()
			}
			Asked::All => {
				let everyone = lists::everyone_of( self.instance.id );
				if self.sight.list( everyone )?.is_none() {
					let message =
						"An admin has to open the app once before others can use it.";
					return Err( Failure::needs_group( message ).into() );
				}
				[ Who::Group( everyone ) ].into()
			}
			Asked::These( names ) => self.find_named( "seen_by" , &names )? ,
		};
		place_for(
			self.tx ,
			collection.id ,
			collection.id ,
			readers.into_iter().map( Reader::of ) ,
			self.now ,
		)
	}

	/// Who sends messages, of those who can read the doc.
	pub fn senders( &self , asked: &Asked , list: Option<Under> ) -> Result<Option<Senders>> {
		let named = match asked {
			Asked::Nobody => return Ok( None ) ,
			Asked::All | Asked::Maker => {
				return Ok( Some( Senders { readers: true , ..Senders::default() } ) );
			}
			Asked::These( names ) => self.find_named( "can_send" , names )? ,
		};
		let mut found = Senders::default();
		for who in named {
			let reads = match ( who , list ) {
				( _ , None ) => false ,
				( Who::Account( account ) , Some( under ) ) => {
					Sight::new( self.tx , account ).in_list( under.list )?.is_some()
				}
				( Who::Group( group ) , Some( under ) ) => {
					let list = self.sight.list( under.list )?;
					list.is_some_and( |list| list.is_on( who ) ) || under.list == group
				}
			};
			if !reads {
				let problem = "Only who can read the doc can send something there.";
				return Err( Failure::bad_input( "can_send" , problem ).into() );
			}
			match who {
				Who::Account( account ) => found.accounts.insert( account ) ,
				Who::Group( group ) => found.groups.insert( group ) ,
			};
		}
		Ok( Some( found ) )
	}

	/// Makes a doc one of the collection, or gives it to somebody. Who could read it still can.
	fn convert(
		&mut self ,
		collection: &Collection ,
		( doc , mut meta ): ( Uuid , Meta ) ,
		owner: Uuid ,
	) -> Result<()> {
		let old = meta.clone();
		let mut readers = match old.list {
			Some( under ) => readers_of( self.tx , under.list )? ,
			None => BTreeMap::new() ,
		};
		if old.owner == collection.id {
			readers.remove( &Who::Account( collection.id ) );
			( meta.maker , meta.through , meta.senders ) = ( None , None , None );
		} else {
			// Without a list it was only theirs.
			readers.entry( Who::Account( old.owner ) ).or_insert( None );
			meta.maker = Some( old.owner );
		}
		readers.remove( &Who::Account( owner ) );
		let readers: Vec<_> =
			readers.into_iter().map( |( who , until )| Reader { who , until } ).collect();
		meta.owner = owner;
		meta.side = None;
		meta.list = if readers.is_empty() && owner != collection.id {
			None
		} else {
			place_for( self.tx , owner , collection.id , readers.into_iter() , self.now )?
		};
		let place = doc_place( collection.id , doc );
		self.leave_list( collection.id , doc , &old , &mut meta )?;
		self.number( collection.id , doc , &mut meta )?;
		self.tx.put( DOC_META , &place , &meta )?;
		for ( place , mut kept ) in self.tx.list::<Kept>( COPIES , &place , None , usize::MAX )? {
			if kept.meta.owner == old.owner && kept.meta.sealed.is_none() {
				kept.meta.owner = owner;
				self.tx.put( COPIES , &place , &kept )?;
			}
		}
		attached::pass_on( self.tx , ( collection.id , doc ) , old.owner , owner )
	}
}

/// A list of the host for these readers, which `manager` has alone. Without readers there is none.
fn place_for(
	tx: &WriteTx ,
	manager: Uuid ,
	collection: Uuid ,
	readers: impl Iterator<Item = Reader> ,
	now: Timestamp ,
) -> Result<Option<Under>> {
	let readers: Vec<_> = readers.collect();
	if readers.is_empty() {
		return Ok( None );
	}
	lists::place_readers( tx , manager , collection , &readers , now ).map( Some )
}

/// Everybody who is on a list, and until when.
fn readers_of( tx: &Tx , id: Uuid ) -> Result<BTreeMap<Who , Option<Timestamp>>> {
	let Some( ( _ , list ) ) = lists::find( tx , id )? else { return Ok( BTreeMap::new() ) };
	if list.kind == Kind::Group {
		return Ok( [ ( Who::Group( id ) , None ) ].into() );
	}
	let now = trusted_now();
	let on = list.members.iter().filter( |one| !one.is_over( now ) );
	Ok( on.filter_map( |one| Some( ( one.who()? , one.until ) ) ).collect() )
}

/// How a change of the settings ended, or what is wrong with them.
pub( crate ) type ChangedTo = Result<Arc<Collection> , String>;

impl Docs {
	/// Changes the settings of a collection that only lambdas write from now on, or not any more, and
	/// with them whose its docs are. `admin` gets those of people who are gone.
	///
	/// # Errors
	///
	/// Those of the disk, if somebody else was faster, or if the host cannot open one of the docs.
	pub( crate ) fn change_writers(
		&self ,
		instance: &Instance ,
		old: &Arc<Collection> ,
		text: &str ,
		admin: Option<Uuid> ,
	) -> Result<ChangedTo> {
		let before = instance.collections.text( old.id )?;
		let here: BTreeSet<_> =
			self.people.others_in( instance.id , false )?.into_iter().map( |one| one.id ).collect();
		let _turn =
			instance.database.turn( Asker::HOST , LONGEST_WAIT ).ok_or_else( Failure::no_room )?;
		let mut is_changed = false;
		let done = self.commit( instance , Whose::host( Timestamp::now() ) , |writer| {
			let new = match instance.collections.change_in( writer.tx , old , text )? {
				Ok( new ) => new ,
				Err( problem ) => return Ok( Err( problem ) ) ,
			};
			is_changed = true;
			let prefix = old.id.as_bytes();
			for ( place , meta ) in writer.tx.list::<Meta>( DOC_META , prefix , None , usize::MAX )? {
				if meta.is_gone_for_good() || ( meta.owner == old.id ) == new.is_written() {
					continue;
				}
				if meta.sealed.is_some() {
					let message =
						"Some docs there are end-to-end, so no lambda can take them over.";
					return Err( Failure::not_possible( message ).into() );
				}
				let owner = if new.is_written() {
					old.id
				} else {
					let maker = meta.maker.filter( |maker| here.contains( maker ) );
					maker.or( admin ).ok_or_else( || {
						let message =
							"You need an account there, for the docs that are nobody's.";
						Failure::not_possible( message )
					})?
				};
				let doc = Uuid::from_slice( &place[ prefix.len().. ] )?;
				writer.convert( &new , ( doc , meta ) , owner )?;
			}
			Ok( Ok( new ) )
		});
		if is_changed && done.is_err() {
			instance.collections.put_back( old , &before )?;
		}
		self.indexes.hold().forget( old.stamp );
		self.people.count_anew();
		done
	}

	/// What was deleted in a collection that only lambdas write, for whoever manages it: when and by
	/// which lambda, and nothing of what is in it.
	pub( crate ) fn written_trash(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		input: &Input ,
	) -> Result<Json> {
		check_written( collection )?;
		let ( limit , prefix ) = ( read_limit( input )? , Due::Trash.prefix( collection.id ) );
		let before = read_cursor( input , &prefix )?;
		if before.is_none() {
			self.end_due( instance , collection , trusted_now() )?;
		}
		instance.database.view( |tx| {
			let found = tx.places_back( TO_DELETE , &prefix , before.as_deref() , limit )?;
			let mut items = Vec::new();
			for place in &found {
				let doc = Uuid::from_slice( &place[ prefix.len() + 8.. ] )?;
				let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection.id , doc ) )?;
				let meta = meta.context( "the trash has a doc that is not there" )?;
				let gone = meta.gone.context( "it is in the trash" )?;
				let until = after( gone.at , collection.keep.in_trash() );
				let body = tx.body( &doc_place( collection.id , doc ) )?;
				items.push( Json::object( [
					( "id" , meta.id.as_str().into() ) ,
					( "uuid" , doc.into() ) ,
					( "through" , meta.through.clone().filter( |_| gone.by.is_some() ).into() ) ,
					( "size" , ( body.map_or( 0 , |body| body.len() ) as u64 ).into() ) ,
					( "deleted" , show_gone( gone.at , None , until ) ) ,
				]));
			}
			let next = found.last().filter( |_| found.len() == limit );
			let next = next.map( |place| write_cursor( place , &prefix ) ).unwrap_or_default();
			debug_assert!( items.iter().all( |one| size_of( one ) < 4096 ) );
			Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ] ) )
		})
	}

	/// Brings a doc of such a collection back for whoever manages it. Who can read it stays as it was.
	pub( crate ) fn restore_written(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		id: &str ,
	) -> Result<Json> {
		check_written( collection )?;
		let id = check_id( "doc" , id )?;
		self.end_due( instance , collection , trusted_now() )?;
		let _turn =
			instance.database.turn( Asker::HOST , LONGEST_WAIT ).ok_or_else( Failure::no_room )?;
		let who = Whose { account: collection.id , ..Whose::host( Timestamp::now() ) };
		let done = self.commit( instance , who , |writer| writer.restore( collection , id ) )?;
		Ok( Json::Object( done ) )
	}
}

fn check_written( collection: &Collection ) -> Result<() , Failure> {
	if collection.is_written() {
		return Ok( () );
	}
	Err( Failure::not_possible( "Everybody brings back their own docs there." ) )
}

/// What somebody can do where a doc is open, if only lambdas change it.
pub( super ) fn what_can( meta: &Meta , sight: &Sight ) -> Result<Can> {
	let sends = meta.senders.as_ref().map_or( Ok( false ) , |senders| senders.has( sight ) )?;
	Ok( if sends { Can::Add } else { Can::Read } )
}
