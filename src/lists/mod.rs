//! Lists say who may do what with the docs that are under them. A group is a list with a name, and
//! a doc that is shared by itself has a list of its own. The host keeps their texts, which people
//! sign, and their secrets, which it cannot open.

mod along;
mod check;
mod feed;
mod groups;
mod guests;
mod joined;
mod save;
mod sight;
mod stands;
mod store;
pub mod text;

pub( crate ) use along::{
	BUCKETS , Common , Heritage , carry_in , copy_some , everybody_on , fits , opens_for , outline ,
	replace , signers_elsewhere , take_in ,
};
pub( crate ) use check::{ check_all , has_version };
pub( crate ) use feed::{ Lost , Position , lose_doc , of_account , thin_lost };
pub( crate ) use groups::{
	Everyone , NamedBy , Reader , count_with , delete_group , docs_of_everyone , due , end_group ,
	end_unused , everyone_of , group_for , groups_of , groups_with_members , heir_of , is_in_any ,
	is_lost , made_groups , missing_in , people_on , place , place_readers , rename_group , size_of ,
	waits_for ,
};
#[ cfg( test ) ]
pub( crate ) use guests::test_has_key;
pub( crate ) use guests::{ Guest , counts , has_guest , met_by , set_guest };
pub( crate ) use joined::{
	Joined , docs_from , docs_under , forget as forget_joined , join , joined , joined_of , note_docs ,
	part , read_joined ,
};
pub( crate ) use save::{ Change , Signer , end_over , forget_account , has_over , mark_due , mark_renewed };
pub( crate ) use sight::Sight;
pub( crate ) use stands::{
	begin as stand_for , clashes , end as stand_apart , fronts , gets_to , merged , show as show_stands ,
	since , with_behind ,
};
pub( crate ) use store::{ SealedSecret , accounts_in , allow_keys , find , read , signed_by };

use serde::{ Deserialize , Serialize };

use crate::encryption::{ UnderList , Uuid };

/// Which list a doc is under: the version that gave the right for its last change, and which of the
/// list's secrets its key is sealed with.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Under {
	pub list: Uuid ,
	pub number: u64 ,
	pub secret: u64 ,
}

impl From<Under> for UnderList {
	fn from( Under { list , number , secret }: Under ) -> Self {
		Self { list , number , secret }
	}
}
