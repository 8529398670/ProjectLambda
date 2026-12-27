//! The overall pick: how private or how convenient everything is. The owner key signs it, so the
//! host can neither make one nor change one.

mod store;
mod text;

use std::collections::{ BTreeSet , HashMap };

pub( crate ) use store::{ Signed , all , check_all , is_current , newest , save };
pub use text::{ Counts , Level , MOST_OWN , Pick , Picked , Reaches , Recovery , Told , Wrong };

use crate::encryption::Uuid;

/// What an instance has to know of the pick for each thing it does with docs.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub( crate ) struct Follows {
	/// What the host can open of each account.
	accounts: HashMap<Uuid , Reaches> ,
	/// The same for an account that came since.
	others: Reaches ,
}

impl Default for Follows {
	fn default() -> Self {
		Self::new( HashMap::new() , Counts::default().host_access )
	}
}

impl Follows {
	pub fn new( accounts: HashMap<Uuid , Reaches> , others: Reaches ) -> Self {
		Self { accounts , others }
	}

	/// Whether the new docs of an account are end-to-end, whatever the collection says.
	pub fn closes( &self , account: Uuid ) -> bool {
		self.accounts.get( &account ).copied().unwrap_or( self.others ) == Reaches::None
	}

	/// Whether the host can open the docs of an account by itself. It never can as long as it does
	/// not know whose account that is.
	pub fn opens( &self , account: Uuid ) -> bool {
		self.accounts.get( &account ) == Some( &Reaches::All )
	}

	pub fn opens_all( &self , accounts: &BTreeSet<Uuid> ) -> bool {
		!accounts.is_empty() && accounts.iter().all( |account| self.opens( *account ) )
	}

	/// Whether there is anybody whose docs it can open.
	pub fn opens_any( &self ) -> bool {
		self.accounts.values().any( |reaches| *reaches == Reaches::All )
	}
}
