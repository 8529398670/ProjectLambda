//! The overall pick: how private or how convenient everything is. The owner key signs it, so the
//! host can neither make one nor change one.

mod store;
mod text;

use std::collections::{ BTreeSet , HashMap };

pub( crate ) use store::{ Signed , all , check_all , is_current , newest , save };
pub use text::{ Counts , Level , MOST_OWN , Pick , Picked , Reaches , Recovery , Told , Wrong };

use crate::encryption::Uuid;

/// What counts for the docs of one account.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( crate ) struct Access {
	/// What the host can open.
	pub host: Reaches ,
	/// What API keys can open.
	pub keys: Reaches ,
}

impl From<Counts> for Access {
	fn from( counts: Counts ) -> Self {
		Self { host: counts.host_access , keys: counts.key_access }
	}
}

/// What an instance has to know of the pick for each thing it does with docs.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub( crate ) struct Follows {
	accounts: HashMap<Uuid , Access> ,
	/// For an account that came since.
	others: Access ,
}

impl Default for Follows {
	fn default() -> Self {
		Self::new( HashMap::new() , Counts::default().into() )
	}
}

impl Follows {
	pub fn new( accounts: HashMap<Uuid , Access> , others: Access ) -> Self {
		Self { accounts , others }
	}

	/// Whether the new docs of an account are end-to-end, whatever the collection says.
	pub fn closes( &self , account: Uuid ) -> bool {
		self.accounts.get( &account ).unwrap_or( &self.others ).host == Reaches::None
	}

	/// Whether the host opens nothing of anybody who has no pick of their own.
	pub fn closes_others( &self ) -> bool {
		self.others.host == Reaches::None
	}

	/// What the API keys of an account can open.
	pub fn keys_of( &self , account: Uuid ) -> Reaches {
		self.accounts.get( &account ).unwrap_or( &self.others ).keys
	}

	/// Whether the host can open the docs of an account by itself. It never can as long as it does
	/// not know whose account that is.
	pub fn opens( &self , account: Uuid ) -> bool {
		self.accounts.get( &account ).is_some_and( |access| access.host == Reaches::All )
	}

	pub fn opens_all( &self , accounts: &BTreeSet<Uuid> ) -> bool {
		!accounts.is_empty() && accounts.iter().all( |account| self.opens( *account ) )
	}

	/// Whether there is anybody whose docs it can open.
	pub fn opens_any( &self ) -> bool {
		self.accounts.values().any( |access| access.host == Reaches::All )
	}
}
