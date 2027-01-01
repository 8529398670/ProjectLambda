//! What one account may do with docs, at one moment.

use std::cell::{ OnceCell , RefCell };
use std::collections::HashMap;
use std::rc::Rc;

use anyhow::Result;
use jiff::Timestamp;

use super::store::{ Heirs , everyone , find , has_key , heirs_of , opens };
use super::text::{ Can , Kind , List , Rights , Who };
use crate::encryption::Uuid;
use crate::keeping::trusted_now;
use crate::links;
use crate::store::Tx;

/// Looks up each list once, however many docs are under it.
pub( crate ) struct Sight<'a> {
	pub( crate ) tx: &'a Tx ,
	pub account: Uuid ,
	now: Timestamp ,
	lists: RefCell<HashMap<Uuid , Option<Rc<List>>>> ,
	rights: RefCell<HashMap<Uuid , Option<Found>>> ,
	link: OnceCell<Option<links::Shown>> ,
}

/// The rights in one list.
#[ derive( Clone , Copy , Debug ) ]
struct Found {
	rights: Rights ,
	/// Whether the account can have the secret. Without it, it waits for a manager's browser.
	opens: bool ,
}

/// What an account may do with everything that it owns and that is under no list.
const OWN: Rights = Rights { can: Can::Change , manages: true };

/// What it may do with old copies from under a list of another place.
const OLD: Rights = Rights { can: Can::Read , manages: false };

impl<'a> Sight<'a> {
	pub fn new( tx: &'a Tx , account: Uuid ) -> Self {
		let ( lists , rights ) = ( RefCell::default() , RefCell::default() );
		Self { tx , account , now: trusted_now() , lists , rights , link: OnceCell::new() }
	}

	/// The newest version of a list.
	pub fn list( &self , id: Uuid ) -> Result<Option<Rc<List>>> {
		if let Some( known ) = self.lists.borrow().get( &id ) {
			return Ok( known.clone() );
		}
		let found = find( self.tx , id )?.map( |( _ , list )| Rc::new( list ) );
		self.lists.borrow_mut().insert( id , found.clone() );
		Ok( found )
	}

	fn find( &self , id: Uuid ) -> Result<Option<Found>> {
		if let Some( known ) = self.rights.borrow().get( &id ) {
			return Ok( *known );
		}
		let mut found = None;
		if let Some( list ) = self.list( id )? {
			// A link is on no list, also not on that of everybody. It shows one, for as long as its
			// maker manages that.
			if let Some( shown ) = self.link()? {
				let is_shown =
					shown.is_some_and( |( list_id , by )| list_id == id && list.is_managed_by( by ) );
				found = is_shown.then_some( Found {
					rights: Rights { can: Can::Read , manages: false } ,
					opens: true ,
				});
				self.rights.borrow_mut().insert( id , found );
				return Ok( found );
			}
			let mut groups = HashMap::new();
			for group in list.groups() {
				if let Some( group ) = self.list( group )?.filter( |one| one.kind == Kind::Group ) {
					groups.insert( group.id , group );
				}
			}
			let group = |id| groups.get( &id ).map( |group| &**group );
			let mut own = list.rights( self.account , self.now , group );
			// A new account is in the group of everybody at once. Only the secret has to wait until
			// a browser gives it.
			if let Some( everyone ) = everyone( self.tx )? {
				let can = if id == everyone {
					Some( Can::Change )
				} else {
					list.what_can( Who::Group( everyone ) , self.now )
				};
				if let Some( can ) = can.filter( |_| {
					!groups.get( &everyone ).is_some_and( |one| one.has( self.account ) )
						&& !list.has( self.account )
				}) {
					let rights = own.unwrap_or( Rights { can , manages: false } );
					own = Some( Rights { can: rights.can.max( can ) , ..rights } );
				}
			}
			if let Some( rights ) = own {
				found = Some( Found { rights , opens: opens( self.tx , &list , self.account )? } );
			} else if let Some( heirs ) = heirs_of( self.tx , id )? {
				let opens = self.inherits( &list , &heirs , group )?;
				found = opens.map( |opens| Found { rights: OLD , opens } );
			}
		}
		self.rights.borrow_mut().insert( id , found );
		Ok( found )
	}

	/// Whether the account gets to a list that came along from another place: none if it does not, and
	/// otherwise whether it can have the secret.
	fn inherits<'b>(
		&self ,
		list: &List ,
		heirs: &Heirs ,
		group: impl Fn( Uuid ) -> Option<&'b List> ,
	) -> Result<Option<bool>> {
		if let Some( was ) = heirs.accounts.get( &self.account )
			&& list.rights( *was , self.now , group ).is_some()
		{
			return Ok( Some( opens( self.tx , list , *was )? ) );
		}
		let mut best = None;
		if let Some( heir ) = heirs.group
			&& let Some( found ) = self.find( heir )?
		{
			best = Some( found.opens && has_key( self.tx , list.id , heir )? );
		}
		// A list with a group on it goes by where that group went.
		for on in list.groups() {
			if heirs_of( self.tx , on )?.is_some()
				&& let Some( found ) = self.find( on )?
			{
				let opens = found.opens && has_key( self.tx , list.id , on )?;
				best = Some( opens || best.unwrap_or_default() );
			}
		}
		Ok( best )
	}

	/// What this shows, if the account is no person but a link.
	fn link( &self ) -> Result<Option<links::Shown>> {
		if let Some( known ) = self.link.get() {
			return Ok( *known );
		}
		let found = links::view_of( self.tx , self.account , self.now )?;
		Ok( *self.link.get_or_init( || found ) )
	}

	/// What the account may do with the docs of a list.
	pub fn in_list( &self , id: Uuid ) -> Result<Option<Rights>> {
		Ok( self.find( id )?.map( |found| found.rights ) )
	}

	/// What it may do with a doc of this owner. Under a list, only the list counts. A sealed doc
	/// is nothing to somebody who does not have the list's secret yet.
	pub fn of( &self , owner: Uuid , list: Option<Uuid> , is_sealed: bool ) -> Result<Option<Rights>> {
		let Some( list ) = list else { return Ok( ( owner == self.account ).then_some( OWN ) ) };
		let found = self.find( list )?.filter( |found| found.opens || !is_sealed );
		Ok( found.map( |found| found.rights ) )
	}
}
