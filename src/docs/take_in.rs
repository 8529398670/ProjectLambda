//! Takes docs from an export into the instance of this host. It only ever adds. A doc that is here
//! in another state is for the owner's browser, which saves it as any change, so that whoever
//! follows the doc can check who made it.

use std::cell::RefCell;
use std::collections::{ BTreeMap , BTreeSet , HashMap };

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::carrying::Route;
use super::copies::Kept;
use super::holder::plain_keys;
use super::permits::Permits;
use super::reseal::Keys;
use super::write::{ Who , Writer };
use super::{ AT_ONCE , Docs , Meta , doc_place , find , id_place , permits , rights };
use crate::actions;
use crate::attached;
use crate::backup::early;
use crate::collections::Collection;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::links;
use crate::lists;
use crate::people::Instance;
use crate::store::{ COPIES , DOC_IDS , DOC_META , IMPORTED , Tx , WriteTx };
use crate::wire::Failure;

/// How many docs are saved at once.
const STEP: usize = 100;

/// What an export has for one doc.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum Fit {
	/// It is not here, and can be as it is.
	New ,
	/// It is not here, and the host can give it to somebody else.
	Anew ,
	/// It was here with the same change, and only an undone import took it away.
	Back ,
	/// There is nothing to do.
	Same ,
	/// The owner's browser has to save it. It says whether something else is here in its place.
	Waits { is_clash: bool } ,
	/// Nobody here has the key.
	Closed ,
}

/// What became of a doc of an import.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
enum Imported {
	/// The host has added it with this revision.
	Added( u64 ) ,
	/// The browser is done with it.
	Done ,
}

/// One collection of an export, and where its docs go.
pub struct Taking<'a> {
	pub import: Uuid ,
	pub from: &'a Instance ,
	pub to: &'a Instance ,
	/// Its UUID in the export.
	pub collection: Uuid ,
	/// The one of this host, if there is one yet.
	pub here: Option<Uuid> ,
	/// Whether what was signed there is right here too: it is the same instance and collection.
	pub is_same: bool ,
	/// The accounts of this host that the export has too.
	pub accounts: BTreeSet<Uuid> ,
	/// Their keys that are the same.
	pub keys: BTreeSet<( Uuid , u64 )> ,
	/// The account of the owner for which the browser opens and saves what waits for it.
	pub own: Option<Uuid> ,
	/// Who gets the docs, if they are those of one person.
	pub into: Option<Into> ,
	/// What was found of the lists of the export.
	pub lists: RefCell<HashMap<Uuid , OfList>> ,
}

/// The account that gets the docs of somebody from another host.
#[ derive( Clone , Debug ) ]
pub struct Into {
	pub account: Uuid ,
	/// Every account of the export. What any of them did there, this one did here.
	pub was: BTreeSet<Uuid> ,
}

/// What can be done with the docs under a list of an export.
#[ derive( Clone , Copy , Debug ) ]
pub struct OfList {
	/// Whether they can be under it here too.
	fits: bool ,
	/// Whether the browser opens them if they are end-to-end.
	opens: bool ,
}

/// How many docs there are of each kind.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Counts {
	pub new: u64 ,
	pub same: u64 ,
	/// Those that wait for a browser although nothing is in their place.
	pub waiting: u64 ,
	pub clashes: u64 ,
	pub closed: u64 ,
	/// The lists of those that a browser still has to save.
	pub lists: BTreeSet<Uuid> ,
}

impl Taking<'_> {
	/// Where it is noted what became of a doc, by the collection of this host. That one can have
	/// another UUID than in the export.
	fn place( &self , doc: Uuid ) -> Vec<u8> {
		self.place_in( self.here.unwrap_or( self.collection ) , doc )
	}

	fn place_in( &self , here: Uuid , doc: Uuid ) -> Vec<u8> {
		[ self.import.as_bytes() , here.as_bytes() , doc.as_bytes() ].concat()
	}

	fn list( &self , to: &Tx , id: Uuid ) -> Result<OfList> {
		if let Some( found ) = self.lists.borrow().get( &id ) {
			return Ok( *found );
		}
		let found = self.from.database.view( |there| {
			let common = lists::Common { accounts: &self.accounts , keys: &self.keys };
			let opens = |own| lists::opens_for( there , id , own , &self.keys );
			Ok( OfList {
				fits: self.is_same && lists::fits( to , there , id , common )? ,
				opens: self.own.map( opens ).transpose()?.unwrap_or( false ) ,
			})
		})?;
		self.lists.borrow_mut().insert( id , found );
		Ok( found )
	}

	/// Says what to do with a doc. There is nothing for one that is gone for good.
	fn fit( &self , to: &Tx , doc: Uuid , meta: &Meta ) -> Result<Option<Fit>> {
		let Some( into ) = &self.into else { return self.fit_as_it_is( to , doc , meta ) };
		if into.account == meta.owner {
			let fit = self.fit_as_it_is( to , doc , meta )?;
			let is_settled = !matches!( fit , Some( Fit::Waits { .. } | Fit::Closed ) );
			// Only the owner's browser can save what waits, and only for the owner.
			if is_settled || self.own == Some( into.account ) {
				return Ok( fit );
			}
		}
		if meta.is_gone_for_good() {
			return Ok( None );
		}
		let own = self.here.map( |here| to.get::<Meta>( DOC_META , &doc_place( here , doc ) ) );
		let own = own.transpose()?.flatten().filter( |own| !own.is_gone_for_good() );
		if let Some( ( own , here ) ) = own.zip( self.here ) {
			let was_undone = own.gone.is_some_and( |gone| gone.by.is_none() )
				&& ( own.owner , own.revision ) == ( into.account , meta.revision );
			let is_back = was_undone
				&& meta.gone.is_none()
				&& find( to , self.to , here , &own.id )?.is_none_or( |( other , _ )| other == doc );
			return Ok( Some( if is_back { Fit::Back } else { Fit::Same } ) );
		}
		Ok( match ( meta.gone.is_some() , meta.sealed.is_some() ) {
			( true , _ ) => None ,
			( false , true ) => Some( Fit::Closed ) ,
			( false , false ) => Some( Fit::Anew ) ,
		})
	}

	/// The same for a doc that stays with whoever has it.
	fn fit_as_it_is( &self , to: &Tx , doc: Uuid , meta: &Meta ) -> Result<Option<Fit>> {
		if meta.is_gone_for_good() {
			return Ok( None );
		}
		let place = self.here.map( |here| doc_place( here , doc ) );
		let own: Option<Meta> = match &place {
			Some( place ) => to.get( DOC_META , place )? ,
			None => None ,
		};
		let ( own , meta_id ) = ( own.filter( |own| !own.is_gone_for_good() ) , &meta.id );
		let named = match self.here {
			Some( here ) => find( to , self.to , here , meta_id )? ,
			None => None ,
		};
		let named = named.filter( |( _ , named )| !named.is_gone_for_good() );
		if let Some( own ) = &own
			&& own.revision == meta.revision
			&& own.action == meta.action
		{
			let was_undone = own.gone.is_some_and( |gone| gone.by.is_none() );
			let is_free = named.is_none_or( |( other , _ )| other == doc );
			let is_back = was_undone && meta.gone.is_none() && is_free;
			return Ok( Some( if is_back { Fit::Back } else { Fit::Same } ) );
		}
		// What is deleted there takes nothing away here.
		let is_clash = own.is_some() || named.is_some();
		if is_clash && meta.gone.is_some() {
			return Ok( Some( Fit::Same ) );
		}
		let list = meta.list.map( |under| self.list( to , under.list ) ).transpose()?;
		// Whoever made its last change signed it with a key that is here too.
		let holds = meta
			.sealed
			.as_ref()
			.is_none_or( |sealed| self.keys.contains( &( meta.signer() , sealed.key_number ) ) );
		// The same goes for what the account signed for an API key that made it.
		let holds = holds
			&& self.from.database.view( |there| rights::is_known( there , meta , &self.keys ) )?;
		// One that is gone for good here is known by its UUID on every device.
		let is_known = match &place {
			Some( place ) => to.get::<Meta>( DOC_META , place )?.is_some() ,
			None => false ,
		};
		let fits = self.is_same && holds && list.is_none_or( |list| list.fits );
		if !is_clash && !is_known && fits && self.accounts.contains( &meta.owner ) {
			return Ok( Some( Fit::New ) );
		}
		let opens = match list {
			_ if meta.sealed.is_none() => true ,
			Some( list ) => list.opens ,
			None => self.own.is_none_or( |own| own == meta.owner ) ,
		};
		if !opens || !holds {
			return Ok( Some( Fit::Closed ) );
		}
		Ok( Some( if meta.gone.is_some() { Fit::Same } else { Fit::Waits { is_clash } } ) )
	}

	fn is_done( &self , to: &Tx , doc: Uuid ) -> Result<bool> {
		Ok( to.get::<Imported>( IMPORTED , &self.place( doc ) )? == Some( Imported::Done ) )
	}

	/// Says what there is to do.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn count( &self ) -> Result<Counts> {
		let mut counts = Counts::default();
		self.each( |doc , meta , to| {
			let fit = self.fit( to , doc , meta )?;
			let is_left = matches!( fit , Some( Fit::Waits { .. } ) ) && !self.is_done( to , doc )?;
			counts.lists.extend( meta.list.filter( |_| is_left ).map( |under| under.list ) );
			let count = match fit {
				None => return Ok( true ) ,
				Some( Fit::New | Fit::Anew | Fit::Back ) => &mut counts.new ,
				Some( Fit::Same ) => &mut counts.same ,
				Some( Fit::Closed ) => &mut counts.closed ,
				Some( Fit::Waits { .. } ) if !is_left => &mut counts.same ,
				Some( Fit::Waits { is_clash: true } ) => &mut counts.clashes ,
				Some( Fit::Waits { is_clash: false } ) => &mut counts.waiting ,
			};
			*count += 1;
			Ok( true )
		})?;
		Ok( counts )
	}

	/// Goes through the docs of the collection until `work` says no.
	fn each( &self , work: impl FnMut( Uuid , &Meta , &Tx ) -> Result<bool> ) -> Result<()> {
		self.each_after( None , work )
	}

	fn each_after(
		&self ,
		after: Option<Uuid> ,
		mut work: impl FnMut( Uuid , &Meta , &Tx ) -> Result<bool> ,
	) -> Result<()> {
		let mut after = after.map( |doc| doc_place( self.collection , doc ) );
		loop {
			let found = self.from.database.view( |tx| {
				tx.list::<Meta>( DOC_META , self.collection.as_bytes() , after.as_deref() , AT_ONCE )
			})?;
			let is_end = found.len() < AT_ONCE;
			after = found.last().map( |( place , _ )| place.clone() );
			let goes_on = self.to.database.view( |to| {
				for ( place , meta ) in &found {
					if !work( Uuid::from_slice( &place[ 16.. ] )? , meta , to )? {
						return Ok( false );
					}
				}
				Ok( true )
			})?;
			if is_end || !goes_on {
				return Ok( () );
			}
		}
	}

	/// Gives docs that wait for a browser, after that one, as the browser gets any doc, with what
	/// is here in the place of each. It stops at `most` bytes.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn waiting( &self , after: Option<Uuid> , count: usize , most: u64 ) -> Result<Json> {
		let ( mut items , mut size , mut permits ) = ( Vec::new() , 0 , Permits::default() );
		let mut under = BTreeSet::new();
		self.each_after( after , |doc , meta , to| {
			let Some( Fit::Waits { is_clash } ) = self.fit( to , doc , meta )? else {
				return Ok( true );
			};
			if self.is_done( to , doc )? {
				return Ok( true );
			}
			let shown = self.from.database.view( |tx| {
				super::reader::show_all( tx , self.from , self.collection , doc , meta )
			})?;
			let keys = plain_keys( self.from , doc , meta )?;
			let files = self
				.from
				.database
				.view( |tx| attached::shown_of( tx , ( self.collection , doc ) , keys.as_ref() ) )?;
			size += super::read::size_of( &shown );
			if !items.is_empty() && size > most {
				return Ok( false );
			}
			items.push( Json::object( [
				( "doc" , shown ) ,
				( "files" , Json::List( files ) ) ,
				( "is_clash" , is_clash.into() ) ,
			]));
			under.extend( meta.list.map( |under| under.list ) );
			self.from.database.view( |tx| permits.add( tx , meta ) )?;
			Ok( items.len() < count )
		})?;
		let field = self.from.database.view( |tx| permits.field( tx ) )?;
		let own = self.own.filter( |_| !under.is_empty() );
		let shown = own.map( |own| self.from.database.view( |tx| lists::outline( tx , &under , own ) ) );
		let shown = shown.transpose()?.map( |shown| ( "lists" , shown ) );
		let fields = [ ( "items" , Json::List( items ) ) ].into_iter().chain( field ).chain( shown );
		Ok( Json::object( fields ) )
	}

	/// Remembers that the browser is done with a doc.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn done( &self , doc: Uuid ) -> Result<()> {
		self.to.database.update( |tx| tx.replace( IMPORTED , &self.place( doc ) , &Imported::Done ) )
	}
}

impl Docs {
	/// Adds every doc that can be here as it is. It can end at any time and be done again.
	/// `link` puts the bytes of files where they belong.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn take_in(
		&self ,
		taking: &Taking<'_> ,
		collection: &Collection ,
		link: impl Fn( Uuid ) -> Result<()> ,
	) -> Result<u64> {
		let mut fits = Vec::new();
		taking.each( |doc , meta , to| {
			if matches!( taking.fit( to , doc , meta )? , Some( Fit::New | Fit::Anew | Fit::Back ) ) {
				fits.push( doc );
			}
			Ok( true )
		})?;
		let mut count = 0;
		for some in fits.chunks( STEP ) {
			count += self.commit( taking.to , Who::host( Timestamp::now() ) , |writer| {
				let mut count = 0;
				taking.from.database.view( |from| {
					for doc in some {
						count += u64::from(
							writer.take_in( taking , collection , from , *doc , &link )? ,
						);
					}
					Ok( () )
				})?;
				Ok( count )
			})?;
		}
		self.indexes.hold().forget( collection.stamp );
		Ok( count )
	}

	/// Moves what an import has added into the trash, unless it was changed since. It gives how
	/// many went and how many stayed.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn take_out( &self , instance: &Instance , import: Uuid ) -> Result<( u64 , u64 )> {
		let all = instance
			.database
			.view( |tx| tx.list::<Imported>( IMPORTED , import.as_bytes() , None , usize::MAX ) )?;
		let ( mut went , mut stayed ) = ( 0 , 0 );
		for some in all.chunks( STEP ) {
			let done = self.commit( instance , Who::host( Timestamp::now() ) , |writer| {
				let ( mut went , mut stayed ) = ( 0 , 0 );
				for ( place , what ) in some {
					writer.tx.delete( IMPORTED , place )?;
					let Imported::Added( revision ) = what else { continue };
					let doc = Uuid::from_slice( &place[ 32.. ] )?;
					let id = Uuid::from_slice( &place[ 16..32 ] )?;
					let Some( collection ) = instance.collections.by_id( id ) else { continue };
					let meta: Option<Meta> = writer.tx.get( DOC_META , &doc_place( id , doc ) )?;
					match meta.filter( |meta| meta.gone.is_none() ) {
						Some( meta ) if meta.revision == *revision => {
							writer.end( &collection , doc , meta )?;
							went += 1;
						}
						Some( _ ) => stayed += 1 ,
						None => {}
					}
				}
				Ok( ( went , stayed ) )
			})?;
			( went , stayed ) = ( went + done.0 , stayed + done.1 );
		}
		Ok( ( went , stayed ) )
	}
}

/// Forgets what was noted about an import.
pub( crate ) fn forget_import( tx: &WriteTx , import: Uuid ) -> Result<()> {
	tx.delete_all( IMPORTED , import.as_bytes() )
}

/// Takes along what was done, so that it can still be undone. It is only for an instance where
/// nothing was ever done: in any other, the docs can be newer than what the export says of them. `keys` are the keys of accounts that are the same in both.
pub( crate ) fn take_actions(
	from: &Instance ,
	to: &Instance ,
	keys: &BTreeSet<( Uuid , u64 )> ,
) -> Result<()> {
	if to.database.view( actions::is_any )? {
		return Ok( () );
	}
	from.database.view( |tx| {
		to.database.update( |out| {
			// Something can have been done there since.
			if actions::is_any( out )? {
				return Ok( () );
			}
			tx.write_into( &to.database , out , |bucket , _| actions::BUCKETS.contains( &bucket ) )?;
			for permit in actions::permits_of( tx )? {
				permits::take( tx , out , permit )?;
			}
			for key in actions::keys_in( tx )? {
				rights::take_key( tx , out , key , Some( keys ) )?;
			}
			actions::settle( out )
		})
	})
}

impl Writer<'_> {
	fn take_in(
		&mut self ,
		taking: &Taking<'_> ,
		collection: &Collection ,
		from: &Tx ,
		doc: Uuid ,
		link: &impl Fn( Uuid ) -> Result<()> ,
	) -> Result<bool> {
		if !self.instance.collections.is_current( collection ) {
			return Err( Failure::too_busy( std::time::Duration::from_secs( 1 ) ).into() );
		}
		let ( old_place , place ) =
			( doc_place( taking.collection , doc ) , doc_place( collection.id , doc ) );
		let meta: Meta = from.get( DOC_META , &old_place )?.context( "a doc of the export" )?;
		let revision = meta.revision;
		match taking.fit( self.tx , doc , &meta )? {
			Some( Fit::Back ) => {
				let own: Meta = self.tx.get( DOC_META , &place )?.context( "it was just there" )?;
				self.bring_back( collection.id , doc , &own )?;
			}
			Some( Fit::New ) => self.add_as_it_is( taking , collection.id , from , doc , meta , link )? ,
			Some( Fit::Anew ) => {
				let into = taking.into.as_ref().context( "nobody gets it" )?;
				let route = Route {
					id: taking.import ,
					from: taking.from ,
					to: taking.to ,
					collections: BTreeMap::from( [ ( taking.collection , collection.id ) ] ) ,
					accounts: into.was.iter().map( |old| ( *old , into.account ) ).collect() ,
					owners: BTreeSet::from( [ meta.owner ] ) ,
					lists: meta.list.iter().map( |under| under.list ).collect() ,
					group: None ,
					is_hidden: false ,
					is_copy: true ,
				};
				self.copy_in( &route , from , ( taking.collection , doc ) , link )?;
			}
			_ => return Ok( false ) ,
		}
		self.tx.put(
			IMPORTED ,
			&taking.place_in( collection.id , doc ) ,
			&Imported::Added( revision ) ,
		)?;
		Ok( true )
	}

	fn add_as_it_is(
		&mut self ,
		taking: &Taking<'_> ,
		collection: Uuid ,
		from: &Tx ,
		doc: Uuid ,
		mut meta: Meta ,
		link: &impl Fn( Uuid ) -> Result<()> ,
	) -> Result<()> {
		let keys = Keys { old: &taking.from.keys , new: &self.instance.keys };
		let place = doc_place( collection , doc );
		let body = from.body( &doc_place( taking.collection , doc ) )?.context( "a doc has no body" )?;
		self.take_room( body.len() as u64 )?;
		keys.rewrap( doc , &mut meta )?;
		// A deleted one can have lost its ID to another before it was exported.
		let has_id = find( from , taking.from , taking.collection , &meta.id )?
			.is_some_and( |( other , _ )| other == doc );
		if has_id {
			self.tx.put( DOC_IDS , &id_place( self.instance , collection , &meta.id ) , &doc )?;
		}
		if let Some( under ) = meta.list {
			lists::take_in( from , self.tx , self.instance.id , under.list , self.now )?;
		}
		meta.change = 0;
		self.number( collection , doc , &mut meta )?;
		self.tx.put_body( &place , &body )?;
		self.tx.put( DOC_META , &place , &meta )?;
		early::come_back( self.tx , collection , doc )?;
		super::trash::list_due( self.tx , collection , doc , None , Some( &meta ) )?;
		rights::take( from , self.tx , &meta , Some( &taking.keys ) )?;
		if let Some( permit ) = permits::permit_of( &meta ) {
			permits::take( from , self.tx , permit )?;
		}
		let prefix = doc_place( taking.collection , doc );
		for ( old , mut kept ) in from.list::<Kept>( COPIES , &prefix , None , usize::MAX )? {
			let body = from.old_body( &old )?.context( "an old copy has no body" )?;
			self.take_room( body.len() as u64 )?;
			keys.rewrap( doc , &mut kept.meta )?;
			let own = [ &place[ .. ] , &old[ 32.. ] ].concat();
			self.tx.put_old_body( &own , &body )?;
			self.tx.put( COPIES , &own , &kept )?;
			rights::take( from , self.tx , &kept.meta , Some( &taking.keys ) )?;
			if let Some( permit ) = permits::permit_of( &kept.meta ) {
				permits::take( from , self.tx , permit )?;
			}
		}
		links::take_in( from , self.tx , ( taking.collection , doc ) , collection )?;
		for id in attached::take_in( from , self.tx , ( taking.collection , doc ) , collection )? {
			link( id )?;
		}
		Ok( () )
	}
}
