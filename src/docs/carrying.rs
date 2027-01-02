//! Carries docs to another place, with their old copies and files. Until the switch they belong to
//! an account or a list there that nobody has yet, so nobody can see them, and the old place goes on
//! as usual. Nothing is taken from there before everything has arrived.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::copies::Kept;
use super::permits::{ self , Permits , permit_of };
use super::read::describe;
use super::reader::data_for_host;
use super::reseal::Keys;
use super::sealed::state_of;
use super::trash::list_due;
use super::write::{ Who , Writer };
use super::{ AT_ONCE , Docs , LONGEST_WAIT , Meta , Sealed , doc_place , find , id_place , once , rights };
use crate::actions;
use crate::attached;
use crate::carry::SignedIn;
use crate::collections::Collection;
use crate::encryption::{ DocChange , SignPublicKey , Uuid , WRAPPED_KEY_SIZE };
use crate::json::Json;
use crate::links;
use crate::lists::{ self , Heritage , SealedSecret , Sight , Under };
use crate::people::Instance;
use crate::room::Asker;
use crate::store::{ CARRIED , COPIES , DOC_IDS , DOC_META , Tx };
use crate::wire::Failure;

/// How many docs are carried in one step, so that others can save in between.
const STEP: usize = 100;

/// A doc that has arrived, until the move that brought it is over.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Carried {
	/// Its collection in the old place, and in the new one.
	pub from: Uuid ,
	pub to: Uuid ,
	/// The number of its last change there when it was carried. Another one means that it has to
	/// be carried again.
	pub change: u64 ,
	/// Whether something of it is signed with the old account, so that a browser has to know where
	/// that went.
	#[ serde( default ) ]
	pub is_signed: bool ,
	/// Whose it was, and its ID there, if it has another one now.
	#[ serde( default ) ]
	pub named: Option<( Uuid , String )> ,
}

/// What goes along, and as whose.
pub( crate ) struct Route<'a> {
	pub id: Uuid ,
	pub from: &'a Instance ,
	pub to: &'a Instance ,
	/// The collections of the old place, each with the one that its docs go to.
	pub collections: BTreeMap<Uuid , Uuid> ,
	/// The accounts of the old place, each with the one that they are there.
	pub accounts: BTreeMap<Uuid , Uuid> ,
	/// Those of which all docs go along that nobody else has.
	pub owners: BTreeSet<Uuid> ,
	/// The lists of which the docs go along.
	pub lists: BTreeSet<Uuid> ,
	/// The group that goes, if its docs can be put under the new one.
	pub group: Option<GroupRoute> ,
	/// Whether whoever gets the docs has an account there already, which could see them.
	pub is_hidden: bool ,
	/// Whether it is a copy out of a file, for which nobody signs where anything went. Then sealed old
	/// copies of docs that are readable now stay out, because nobody could check them.
	pub is_copy: bool ,
}

/// Where the docs of a group go.
pub( crate ) struct GroupRoute {
	pub group: Uuid ,
	/// The new group as it is now.
	pub under: Under ,
	/// The secret of the old one, sealed for it.
	pub key: SealedSecret ,
	/// Who gets the docs of those who are not there.
	pub heir: Uuid ,
}

/// A doc as a browser wrapped and signed it for the new place.
pub( crate ) struct Resigned {
	pub doc: Uuid ,
	pub collection: Uuid ,
	pub revision: u64 ,
	/// The account there that signed it.
	pub account: Uuid ,
	pub key_number: u64 ,
	pub key: Vec<u8> ,
	pub files_keys: Option<Vec<u8>> ,
	pub signature: Vec<u8> ,
	pub list: Option<Under> ,
}

/// Whose docs cannot be saved for a moment, because what is left of them is being carried. It is in
/// the database of the old place, so a save sees it or is carried too.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Held {
	accounts: BTreeSet<Uuid> ,
	lists: BTreeSet<Uuid> ,
}

/// Where that is. All marks have longer places.
const HELD: &[ u8 ] = b"held";

/// Checks that a doc can be changed now.
pub( super ) fn check_held( tx: &Tx , meta: &Meta ) -> Result<()> {
	let held: Option<Held> = tx.get( CARRIED , HELD )?;
	let is_held = held.is_some_and( |held| match meta.list {
		None => held.accounts.contains( &meta.owner ) ,
		Some( under ) => held.lists.contains( &under.list ) ,
	});
	if is_held { Err( Failure::moving().into() ) } else { Ok( () ) }
}

/// How many docs of a list the preview of a move names.
const NAMED: u64 = 3;

/// What somebody shares in one collection under one list.
#[ derive( Clone , Debug , Default ) ]
pub( crate ) struct Shared {
	pub docs: u64 ,
	pub names: Vec<String> ,
}

/// What is left to carry.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq ) ]
pub( crate ) struct Left {
	pub host: u64 ,
	/// Those that only a browser can carry.
	pub browser: u64 ,
}

/// What goes along with docs that a browser is shown, each part once.
#[ derive( Default ) ]
pub( crate ) struct Proofs( Permits );

/// Where the new place notes that a move counts.
fn counted( carry: Uuid ) -> Vec<u8> {
	[ b"counts " , carry.as_bytes() ].concat()
}

/// Where the new place keeps, for good, which doc had a chosen ID that was taken there.
fn name_place( owner: Uuid , collection: Uuid , id: &str ) -> Vec<u8> {
	[ b"named " , owner.as_bytes() , collection.as_bytes() , id.as_bytes() ].concat()
}

/// Whether the docs that a move brings count already.
pub( super ) fn counts( tx: &Tx , carry: Uuid ) -> Result<bool> {
	Ok( tx.get::<bool>( CARRIED , &counted( carry ) )?.unwrap_or( false ) )
}

impl Route<'_> {
	/// Has everything that arrived count, with one write.
	pub fn count( &self ) -> Result<()> {
		self.to.database.update( |tx| tx.replace( CARRIED , &counted( self.id ) , &true ) )
	}

	fn place( &self , doc: Uuid ) -> Vec<u8> {
		[ self.id.as_bytes() , doc.as_bytes() ].concat()
	}

	/// The collections in which something goes along.
	pub fn used( &self ) -> Result<BTreeSet<Uuid>> {
		let mut used = BTreeSet::new();
		self.each( |collection , _ , _| {
			used.insert( collection );
			Ok( true )
		})?;
		Ok( used )
	}

	/// Whether a doc goes along: one that only its owner has, or one under a list that goes. Of a
	/// person that is only what is their own.
	fn takes( &self , meta: &Meta ) -> bool {
		!meta.is_gone_for_good()
			&& match meta.list {
				None => self.owners.contains( &meta.owner ) ,
				Some( under ) => {
					self.lists.contains( &under.list )
						&& ( self.owners.is_empty() || self.owners.contains( &meta.owner ) )
				}
			}
	}

	/// Goes through the docs that go along, until `work` says no.
	fn each( &self , mut work: impl FnMut( Uuid , Uuid , &Meta ) -> Result<bool> ) -> Result<()> {
		for collection in self.collections.keys() {
			let mut after = None::<Vec<u8>>;
			loop {
				let part = self.from.database.view( |tx| {
					tx.list::<Meta>( DOC_META , collection.as_bytes() , after.as_deref() , AT_ONCE )
				})?;
				for ( place , meta ) in part.iter().filter( |( _ , meta )| self.takes( meta ) ) {
					if !work( *collection , Uuid::from_slice( &place[ 16.. ] )? , meta )? {
						return Ok( () );
					}
				}
				if part.len() < AT_ONCE {
					break;
				}
				after = part.last().map( |( place , _ )| place.clone() );
			}
		}
		Ok( () )
	}

	fn has_arrived( &self , to: &Tx , doc: Uuid , meta: &Meta ) -> Result<bool> {
		let mark: Option<Carried> = to.get( CARRIED , &self.place( doc ) )?;
		Ok( mark.is_some_and( |mark| mark.change == meta.change ) )
	}

	/// The docs that have not arrived as they are now. `is_sealed` picks those for a browser.
	pub fn left( &self , is_sealed: bool , most: usize ) -> Result<Vec<( Uuid , Uuid )>> {
		let mut found = Vec::new();
		self.each( |collection , doc , meta| {
			let waits = meta.sealed.is_some() == is_sealed
				&& !self.to.database.view( |to| self.has_arrived( to , doc , meta ) )?;
			if waits {
				found.push( ( collection , doc ) );
			}
			Ok( found.len() < most )
		})?;
		Ok( found )
	}

	/// Has saves of these docs wait from now on.
	pub fn hold( &self ) -> Result<()> {
		let held = Held { accounts: self.owners.clone() , lists: self.lists.clone() };
		self.from.database.update( |tx| tx.replace( CARRIED , HELD , &held ) )
	}

	/// Who gets to old lists in the new place.
	fn heritage( &self ) -> Heritage {
		// Whoever leaves a group that went loses its old copies too, so those go by the group.
		let accounts = if self.group.is_some() { BTreeMap::new() } else { self.accounts.clone() };
		let groups = self.group.iter().map( |one| ( one.group , ( one.under.list , one.key.clone() ) ) );
		Heritage { accounts , groups: groups.collect() }
	}

	pub fn let_go( &self ) -> Result<()> {
		self.from.database.update( |tx| tx.delete( CARRIED , HELD ) )
	}

	/// Whether anything that arrived was signed in the old place.
	pub fn has_signed( &self ) -> Result<bool> {
		let mut after = None::<Vec<u8>>;
		loop {
			let part = self.to.database.view( |tx| {
				tx.list::<Carried>( CARRIED , self.id.as_bytes() , after.as_deref() , AT_ONCE )
			})?;
			if part.iter().any( |( _ , mark )| mark.is_signed ) {
				return Ok( true );
			}
			if part.len() < AT_ONCE {
				return Ok( false );
			}
			after = part.last().map( |( place , _ )| place.clone() );
		}
	}

	pub fn count_left( &self ) -> Result<Left> {
		let mut left = Left::default();
		self.each( |_ , doc , meta| {
			if !self.to.database.view( |to| self.has_arrived( to , doc , meta ) )? {
				*( if meta.sealed.is_some() { &mut left.browser } else { &mut left.host } ) += 1;
			}
			Ok( true )
		})?;
		Ok( left )
	}
}

impl Docs {
	/// Carries the docs that the host can read and that have not arrived as they are now. `link`
	/// puts the bytes of a file where they belong. It can end at any time and be done again.
	pub( crate ) fn carry(
		&self ,
		route: &Route<'_> ,
		link: &dyn Fn( Uuid ) -> Result<()> ,
	) -> Result<u64> {
		let found = route.left( false , usize::MAX )?;
		for some in found.chunks( STEP ) {
			self.carry_some( route , |writer , from| {
				for ( collection , doc ) in some {
					writer.carry( route , from , ( *collection , *doc ) , None , link )?;
				}
				Ok( () )
			})?;
		}
		Ok( found.len() as u64 )
	}

	/// Carries docs that a browser signed for the new place.
	pub( crate ) fn carry_signed(
		&self ,
		route: &Route<'_> ,
		signed: &[ Resigned ] ,
		signer: &SignPublicKey ,
		link: &dyn Fn( Uuid ) -> Result<()> ,
	) -> Result<()> {
		self.carry_some( route , |writer , from| {
			for one in signed {
				writer.carry(
					route ,
					from ,
					( one.collection , one.doc ) ,
					Some( ( one , signer ) ) ,
					link ,
				)?;
			}
			Ok( () )
		})
	}

	/// A doc as it is now, for the browser that carries it, and how large its body is. It is shown as to
	/// its owner, or to `viewer`.
	pub( crate ) fn show_due(
		&self ,
		from: &Instance ,
		( collection , doc ): ( Uuid , Uuid ) ,
		viewer: Option<Uuid> ,
		proofs: &mut Proofs ,
	) -> Result<Option<( Json , usize )>> {
		from.database.view( |tx| {
			let place = doc_place( collection , doc );
			let Some( meta ) = tx.get::<Meta>( DOC_META , &place )? else { return Ok( None ) };
			let Some( sealed ) = &meta.sealed else { return Ok( None ) };
			let body = tx.body( &place )?.context( "a doc has no body" )?;
			let mut shown = describe(
				&Sight::new( tx , viewer.unwrap_or( meta.owner ) ) ,
				&meta ,
				( collection , doc ) ,
				false ,
			)?;
			shown.insert( "by".to_owned() , meta.by.into() );
			shown.insert( "deleted".to_owned() , meta.says_deleted().into() );
			shown.insert( "sealed".to_owned() , sealed.show( &meta , &body , false ) );
			proofs.0.add( tx , &meta )?;
			Ok( Some( ( Json::Object( shown ) , body.len() ) ) )
		})
	}

	/// What a browser needs to check who made the changes in docs that it was shown.
	pub( crate ) fn show_proofs(
		&self ,
		from: &Instance ,
		proofs: &Proofs ,
	) -> Result<Vec<( &'static str , Json )>> {
		from.database.view( |tx| proofs.0.field( tx ) )
	}

	/// The docs of somebody's old account whose IDs were taken here: the collection, the ID that each
	/// had, and the one that it has.
	pub( crate ) fn renamed( &self , to: &Instance , owner: Uuid ) -> Result<Vec<( Uuid , String , Uuid )>> {
		let prefix = [ b"named " , owner.as_bytes() ].concat();
		let all = to.database.view( |tx| tx.list::<Uuid>( CARRIED , &prefix , None , usize::MAX ) )?;
		let read = |( place , doc ): ( Vec<u8> , Uuid )| {
			let ( collection , id ) = place[ prefix.len().. ].split_at( 16 );
			Ok( ( Uuid::from_slice( collection )? , String::from_utf8( id.to_vec() )? , doc ) )
		};
		all.into_iter().map( read ).collect()
	}

	/// Has the new place know which changes were saved already that still wait in some browser.
	pub( crate ) fn carry_once( &self , route: &Route<'_> ) -> Result<()> {
		for ( old , new ) in &route.accounts {
			route.from.database.view( |from| {
				route.to.database.update( |to| once::carry( from , to , *old , *new ) )
			})?;
		}
		Ok( () )
	}

	/// The ID that a doc gets in its new place, as a browser has to sign it.
	pub( crate ) fn id_there(
		&self ,
		route: &Route<'_> ,
		( collection , doc ): ( Uuid , Uuid ) ,
	) -> Result<Option<String>> {
		let place = doc_place( collection , doc );
		let meta = route.from.database.view( |tx| tx.get::<Meta>( DOC_META , &place ) )?;
		let Some( ( meta , to ) ) = meta.zip( route.collections.get( &collection ) ) else {
			return Ok( None );
		};
		route.to.database.view( |tx| free_id( tx , route.to , ( *to , doc ) , &meta.id ) ).map( Some )
	}

	/// Counts the docs of a collection that go along with a list.
	pub( crate ) fn count_under(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		list: Uuid ,
	) -> Result<Left> {
		let mut left = Left::default();
		self.each_of( instance , collection , |_ , meta| {
			if meta.list.is_some_and( |under| under.list == list ) && !meta.is_gone_for_good() {
				*( if meta.sealed.is_some() { &mut left.browser } else { &mut left.host } ) += 1;
			}
		})?;
		Ok( left )
	}

	/// Counts the docs of a collection that go along with an account, and those under a list, except
	/// for the lists in `goes`.
	pub( crate ) fn count_own(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		accounts: &[ Uuid ] ,
		goes: &BTreeSet<Uuid> ,
		left: &mut Left ,
		shared: &mut BTreeMap<( Uuid , Uuid ) , Shared> ,
	) -> Result<()> {
		let mut some = Vec::new();
		self.each_of( instance , collection , |doc , meta| {
			if !accounts.contains( &meta.owner ) || meta.is_gone_for_good() {
				return;
			}
			if let Some( under ) = meta.list {
				let found = shared.entry( ( under.list , collection.id ) ).or_default();
				found.docs += 1;
				if found.docs <= NAMED {
					some.push( ( under.list , doc ) );
				}
				if !goes.contains( &under.list ) {
					return;
				}
			}
			*( if meta.sealed.is_some() { &mut left.browser } else { &mut left.host } ) += 1;
		})?;
		for ( list , doc ) in some {
			if let Some( name ) = self.name_for_owner( instance , collection , doc )?
				&& let Some( found ) = shared.get_mut( &( list , collection.id ) )
			{
				found.names.push( name );
			}
		}
		Ok( () )
	}

	/// What a doc is called, if the host can read it or somebody chose its ID.
	pub( crate ) fn name_for_owner(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		doc: Uuid ,
	) -> Result<Option<String>> {
		let place = doc_place( collection.id , doc );
		let meta = instance.database.view( |tx| tx.get::<Meta>( DOC_META , &place ) )?;
		let Some( meta ) = meta else { return Ok( None ) };
		let chosen = meta.id.parse::<Uuid>().is_err().then( || meta.id.clone() );
		if meta.sealed.is_some() {
			return Ok( chosen );
		}
		let data = instance
			.database
			.view( |tx| data_for_host( tx , instance , collection.id , ( doc , &meta ) ) )?;
		let name = data.map( |data| actions::name_of( &data , collection.keep.name_field.as_ref() ) );
		Ok( name.filter( |name| !name.is_empty() ).or( chosen ) )
	}

	fn carry_some(
		&self ,
		route: &Route<'_> ,
		work: impl FnOnce( &mut Writer , &Tx ) -> Result<()> ,
	) -> Result<()> {
		let turn = route.to.database.turn( Asker::HOST , LONGEST_WAIT );
		let _turn = turn.ok_or_else( Failure::no_room )?;
		self.commit( route.to , Who::host( Timestamp::now() ) , |writer| {
			route.from.database.view( |from| work( writer , from ) )
		})
	}

	/// Takes away what has arrived, because the move was given up. The old place has all of it.
	pub( crate ) fn give_up( &self , route: &Route<'_> ) -> Result<()> {
		self.each_mark( route , |writer , doc , mark| {
			writer.forget_name( mark )?;
			writer.take_away( mark.to , doc )
		})
	}

	/// Takes the docs out of the old place after the switch.
	pub( crate ) fn clear( &self , route: &Route<'_> ) -> Result<()> {
		loop {
			let marks = self.marks( route )?;
			if marks.is_empty() {
				return route.to.database.update( |tx| tx.delete( CARRIED , &counted( route.id ) ) );
			}
			if route.is_hidden {
				self.show( route , &marks )?;
			}
			let turn = route.from.database.turn( Asker::HOST , LONGEST_WAIT );
			let _turn = turn.ok_or_else( Failure::no_room )?;
			self.commit( route.from , Who::host( Timestamp::now() ) , |writer| {
				for ( place , mark ) in &marks {
					let doc = Uuid::from_slice( &place[ 16.. ] )?;
					writer.tell_gone( mark.from , doc )?;
					writer.take_away( mark.from , doc )?;
				}
				Ok( () )
			})?;
			// The marks go last, so that a stop in between leaves nothing behind.
			route.to.database.update( |tx| {
				marks.iter().try_for_each( |( place , _ )| tx.delete( CARRIED , place ) )
			})?;
		}
	}

	/// Takes the note off docs that they are arriving. Each gets a new number, so that open tabs hear
	/// of them.
	fn show( &self , route: &Route<'_> , marks: &[ ( Vec<u8> , Carried ) ] ) -> Result<()> {
		let turn = route.to.database.turn( Asker::HOST , LONGEST_WAIT );
		let _turn = turn.ok_or_else( Failure::no_room )?;
		self.commit( route.to , Who::host( Timestamp::now() ) , |writer| {
			for ( place , mark ) in marks {
				let doc = Uuid::from_slice( &place[ 16.. ] )?;
				let place = doc_place( mark.to , doc );
				let found: Option<Meta> = writer.tx.get( DOC_META , &place )?;
				let Some( mut meta ) = found.filter( |meta| meta.arriving.is_some() ) else {
					continue;
				};
				meta.arriving = None;
				writer.number( mark.to , doc , &mut meta )?;
				writer.tx.replace( DOC_META , &place , &meta )?;
				let stamp = writer.stamp_of( mark.to )?;
				writer.unread.insert( stamp );
			}
			Ok( () )
		})
	}

	fn marks( &self , route: &Route<'_> ) -> Result<Vec<( Vec<u8> , Carried )>> {
		route.to.database.view( |tx| tx.list( CARRIED , route.id.as_bytes() , None , STEP ) )
	}

	fn each_mark(
		&self ,
		route: &Route<'_> ,
		work: impl Fn( &mut Writer , Uuid , &Carried ) -> Result<()> ,
	) -> Result<()> {
		loop {
			let marks = self.marks( route )?;
			if marks.is_empty() {
				return Ok( () );
			}
			let turn = route.to.database.turn( Asker::HOST , LONGEST_WAIT );
			let _turn = turn.ok_or_else( Failure::no_room )?;
			self.commit( route.to , Who::host( Timestamp::now() ) , |writer| {
				for ( place , mark ) in &marks {
					work( writer , Uuid::from_slice( &place[ 16.. ] )? , mark )?;
					writer.tx.delete( CARRIED , place )?;
				}
				Ok( () )
			})?;
		}
	}
}

impl Writer<'_> {
	/// Puts one doc into the new place as it is now in the old one, in the place of what was carried
	/// before. What a browser carries comes with its key and its signature for there.
	fn carry(
		&mut self ,
		route: &Route<'_> ,
		from: &Tx ,
		( collection , doc ): ( Uuid , Uuid ) ,
		signed: Option<( &Resigned , &SignPublicKey )> ,
		link: &dyn Fn( Uuid ) -> Result<()> ,
	) -> Result<()> {
		let old_place = doc_place( collection , doc );
		let Some( old ) = from.get::<Meta>( DOC_META , &old_place )?.filter( |meta| route.takes( meta ) )
		else {
			return self.forget_carried( route , doc );
		};
		if route.has_arrived( self.tx , doc , &old )? {
			return Ok( () );
		}
		let to = *route.collections.get( &collection ).context( "a collection has no new place" )?;
		if let Some( there ) = self.instance.collections.by_id( to )
			&& there.is_written()
		{
			return Err( Failure::only_lambdas( &there.name ).into() );
		}
		// What somebody shared themself is theirs alone in the new place.
		let is_alone = !route.owners.is_empty();
		if signed.is_some() != old.sealed.is_some()
			|| old.list.is_some() && route.group.is_none() && !is_alone
		{
			return Err( Failure::changed( Some( old.revision ) ).into() );
		}
		self.forget_carried( route , doc )?;
		let place = doc_place( to , doc );
		let there: Option<Meta> = self.tx.get( DOC_META , &place )?;
		if there.as_ref().is_some_and( |there| !there.is_gone_for_good() ) {
			return Err( Failure::not_possible( "A doc with this UUID is there already." ).into() );
		}
		if let Some( there ) = &there {
			// It was there once, and only the record that it is gone is left.
			self.take_away_as( to , doc , there )?;
		}
		let account = |id: Uuid| route.accounts.get( &id ).copied().unwrap_or( id );
		let heir = route.group.as_ref().map( |group| group.heir );
		let owner = |id: Uuid| route.accounts.get( &id ).copied().or( heir ).unwrap_or( id );
		let id = free_id( self.tx , self.instance , ( to , doc ) , &old.id )?;
		let body = from.body( &old_place )?.context( "a doc has no body" )?;
		self.take_room( body.len() as u64 )?;
		let heritage = route.heritage();
		let keys = Keys { old: &route.from.keys , new: &route.to.keys };
		let mut meta = old.clone();
		keys.rewrap( doc , &mut meta )?;
		( meta.owner , meta.by , meta.id , meta.change ) =
			( owner( old.owner ) , account( old.by ) , id.clone() , 0 );
		meta.arriving = route.is_hidden.then_some( route.id );
		if let Some( ( one , signer ) ) = signed {
			sign_again( ( route.to.id , to , signer ) , one , &body , &mut meta )?;
		}
		if old.list.is_some() {
			let under = route.group.as_ref().map( |group| group.under );
			if old.sealed.is_some() && meta.list != under || under.is_none() && !is_alone {
				return Err( Failure::changed( Some( old.revision ) ).into() );
			}
			meta.list = under;
			if under.is_none() && !route.is_copy {
				let id = ( meta.owner , to , doc );
				super::share_again::note( from , self.tx , id , old.list.context( "no list" )?.list )?;
			}
		}
		if !meta.is_gone_for_good() {
			self.tx.put( DOC_IDS , &id_place( self.instance , to , &meta.id ) , &doc )?;
		}
		self.number( to , doc , &mut meta )?;
		self.tx.put_body( &place , &body )?;
		self.tx.put( DOC_META , &place , &meta )?;
		list_due( self.tx , to , doc , None , Some( &meta ) )?;
		let mut is_signed = old.sealed.is_some();
		for ( kept_place , mut kept ) in from.list::<Kept>( COPIES , &old_place , None , usize::MAX )? {
			if route.is_copy && kept.meta.sealed.is_some() {
				continue;
			}
			let body = from.old_body( &kept_place )?.context( "an old copy has no body" )?;
			self.take_room( body.len() as u64 )?;
			if kept.meta.sealed.is_some() {
				is_signed = true;
				let signer = kept.meta.signer();
				let was = SignedIn {
					instance: route.from.id ,
					collection ,
					account: signer ,
					id: None ,
				};
				let was = kept.meta.signed_in.get_or_insert_with( || Box::new( was ) );
				if kept.meta.id != id && was.id.is_none() {
					was.id = Some( kept.meta.id.clone() );
				}
			} else {
				keys.rewrap( doc , &mut kept.meta )?;
			}
			( kept.meta.owner , kept.meta.by , kept.meta.id ) =
				( owner( kept.meta.owner ) , account( kept.meta.by ) , id.clone() );
			rights::take( from , self.tx , &kept.meta , None )?;
			if let Some( permit ) = permit_of( &kept.meta ) {
				permits::take( from , self.tx , permit )?;
			}
			if let Some( under ) = kept.meta.list {
				lists::carry_in( from , self.tx , under.list , &heritage , self.now )?;
			}
			let own = [ &place[ .. ] , &kept_place[ 32.. ] ].concat();
			self.tx.put_old_body( &own , &body )?;
			self.tx.put( COPIES , &own , &kept )?;
		}
		is_signed |=
			actions::carry( from , self.tx , ( collection , doc ) , ( route.from.id , to ) , &account )?;
		links::take_in( from , self.tx , ( collection , doc ) , to )?;
		for file in attached::take_in( from , self.tx , ( collection , doc ) , to )? {
			attached::give_to( self.tx , file , &account )?;
			link( file )?;
		}
		let named =
			( id != old.id && !old.is_gone_for_good() ).then( || ( old.owner , old.id.clone() ) );
		if let Some( ( owner , id ) ) = &named {
			self.tx.replace( CARRIED , &name_place( *owner , to , id ) , &doc )?;
		}
		let mark = Carried { from: collection , to , change: old.change , is_signed , named };
		self.tx.put( CARRIED , &route.place( doc ) , &mark )?;
		self.unread.insert( self.stamp_of( to )? );
		Ok( () )
	}

	/// Puts a doc that the host can read there as one of somebody else, and keeps no note of it.
	pub( super ) fn copy_in(
		&mut self ,
		route: &Route<'_> ,
		from: &Tx ,
		( collection , doc ): ( Uuid , Uuid ) ,
		link: &dyn Fn( Uuid ) -> Result<()> ,
	) -> Result<()> {
		self.carry( route , from , ( collection , doc ) , None , link )?;
		let place = route.place( doc );
		if let Some( mark ) = self.tx.get::<Carried>( CARRIED , &place )? {
			self.forget_name( &mark )?;
			self.tx.delete( CARRIED , &place )?;
		}
		Ok( () )
	}

	/// Takes away what was carried of a doc before, if there is any.
	fn forget_carried( &mut self , route: &Route<'_> , doc: Uuid ) -> Result<()> {
		let place = route.place( doc );
		if let Some( mark ) = self.tx.get::<Carried>( CARRIED , &place )? {
			self.take_away( mark.to , doc )?;
			self.forget_name( &mark )?;
			self.tx.delete( CARRIED , &place )?;
		}
		Ok( () )
	}

	fn forget_name( &self , mark: &Carried ) -> Result<()> {
		let Some( ( owner , id ) ) = &mark.named else { return Ok( () ) };
		self.tx.delete( CARRIED , &name_place( *owner , mark.to , id ) )
	}

	/// Leaves nothing of a doc that is in another place now.
	fn take_away( &mut self , collection: Uuid , doc: Uuid ) -> Result<()> {
		match self.tx.get::<Meta>( DOC_META , &doc_place( collection , doc ) )? {
			Some( meta ) => self.take_away_as( collection , doc , &meta ) ,
			None => Ok( () ) ,
		}
	}

	/// Has the browsers of everybody who shares a doc forget it, because it is in another place now.
	fn tell_gone( &self , collection: Uuid , doc: Uuid ) -> Result<()> {
		let meta: Option<Meta> = self.tx.get( DOC_META , &doc_place( collection , doc ) )?;
		let Some( list ) = meta.and_then( |meta| meta.list ).map( |under| under.list ) else {
			return Ok( () );
		};
		let mut could = lists::accounts_in( self.tx , list )?;
		could.extend( links::views_of( self.tx , list )? );
		for account in could {
			lists::lose_doc( self.tx , account , collection , doc , self.now )?;
		}
		Ok( () )
	}

	fn take_away_as( &mut self , collection: Uuid , doc: Uuid , meta: &Meta ) -> Result<()> {
		self.erase( collection , doc , meta )?;
		self.unread.insert( self.stamp_of( collection )? );
		Ok( () )
	}

	/// What the memory knows a collection by.
	fn stamp_of( &self , collection: Uuid ) -> Result<Uuid> {
		let found = self.instance.collections.by_id( collection );
		Ok( found.context( "a collection is gone" )?.stamp )
	}
}

/// The ID that a doc has in its new place: its own, or its UUID if that is taken.
pub( super ) fn free_id(
	tx: &Tx ,
	instance: &Instance ,
	( to , doc ): ( Uuid , Uuid ) ,
	id: &str ,
) -> Result<String> {
	let named = find( tx , instance , to , id )?;
	let is_free = named.is_none_or( |( other , meta )| other == doc || meta.is_gone_for_good() );
	Ok( if is_free { id.to_owned() } else { doc.to_string() } )
}

/// Puts the key and the signature for the new place into a doc, if they are right.
pub( super ) fn sign_again(
	( instance , to , signer ): ( Uuid , Uuid , &SignPublicKey ) ,
	one: &Resigned ,
	body: &[ u8 ] ,
	meta: &mut Meta ,
) -> Result<()> {
	let has_files = |keys: Option<&[ u8 ]>| keys.map_or( 0 , <[ u8 ]>::len );
	let files = meta.files_keys.as_ref().map( |keys| URL_SAFE_NO_PAD.decode( keys ) ).transpose()?;
	// The keys of files hang on the key of the doc, which is the same.
	if one.revision != meta.revision
		|| has_files( one.files_keys.as_deref() ) != has_files( files.as_deref() )
		|| one.key.len() != WRAPPED_KEY_SIZE
	{
		return Err( Failure::changed( Some( meta.revision ) ).into() );
	}
	let change = DocChange {
		instance ,
		collection: to ,
		doc: one.doc ,
		account: one.account ,
		revision: meta.revision ,
		deleted: meta.says_deleted() ,
		action: meta.action ,
		key_number: one.key_number ,
		key: &one.key ,
		body ,
		files_keys: one.files_keys.as_deref().unwrap_or_default() ,
		id: &meta.id ,
	};
	signer
		.check( &state_of( &change , one.list ) , &one.signature )
		.map_err( |_| Failure::bad_signature() )?;
	meta.key = URL_SAFE_NO_PAD.encode( &one.key );
	meta.files_keys = one.files_keys.as_ref().map( |keys| URL_SAFE_NO_PAD.encode( keys ) );
	( meta.list , meta.by ) = ( one.list , one.account );
	meta.sealed = Some( Sealed {
		key_number: one.key_number ,
		signature: URL_SAFE_NO_PAD.encode( &one.signature ) ,
		permit: None ,
		lambda: None ,
		right: None ,
		confirmed: None ,
	});
	Ok( () )
}
