//! What is known of who got to a doc or into a group, so that it can be taken back. Only a
//! browser can sign the list that does that, so the host says what to change.

use anyhow::Result;
use jiff::Timestamp;

use super::undo::Group;
use super::{ Meta , doc_place , rights };
use crate::actions::{
	Given , Had , Kept , LambdaCall , Origin , Part , Recorder , Share , Shared , Subject ,
};
use crate::attached;
use crate::collections::Collection;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists::text::{ Can , Kind , List , Member , Who };
use crate::lists::{ self , Sight };
use crate::people::Instance;
use crate::store::{ DOC_META , Tx , WriteTx };
use crate::wire::{ Access , Failure , Input , Reach };

/// What a new version of a list is about, if a person shares something with it.
pub( super ) fn read_what(
	reach: &Reach ,
	instance: &Instance ,
	input: &Input ,
	list: Uuid ,
) -> Result<Option<Shared>> {
	let Some( value ) = input.value( "share" ) else { return Ok( None ) };
	let wrong =
		|| Failure::bad_input( "share" , "share must be an object with a doc, or an empty one." );
	let Json::Object( value ) = value else { return Err( wrong().into() ) };
	let value = Input::from( value.clone() );
	let Some( doc ) = value.optional_text( "doc" )? else { return Ok( Some( Shared::Group( list ) ) ) };
	let collection = super::collection( reach , instance , &value , Access::Write )?.id;
	Ok( Some( Shared::Doc { collection , doc: doc.parse().map_err( |_| wrong() )? } ) )
}

/// Who could do what before a list changes, by the list that counted until then.
pub( super ) fn members_before( tx: &Tx , what: Shared ) -> Result<Vec<Member>> {
	let list = match what {
		Shared::Group( group ) => Some( group ) ,
		Shared::Doc { collection , doc } => {
			let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection , doc ) )?;
			meta.and_then( |meta| meta.list ).map( |under| under.list )
		}
	};
	let Some( list ) = list else { return Ok( Vec::new() ) };
	Ok( match lists::find( tx , list )? {
		Some( ( _ , list ) ) if list.kind == Kind::Group && !matches!( what , Shared::Group( _ ) ) => {
			vec![ Member::group( list.id , Can::Change ) ]
		}
		Some( ( _ , list ) ) => list.members ,
		None => Vec::new() ,
	})
}

fn had( member: &Member ) -> Had {
	Had { can: member.can , manages: member.manages , until: member.until }
}

/// Whether somebody can do more than before, or for longer.
fn is_more( now: Had , before: Had ) -> bool {
	let is_longer = match ( now.until , before.until ) {
		( _ , None ) => false ,
		( None , Some( _ ) ) => true ,
		( Some( now ) , Some( before ) ) => now > before ,
	};
	now.can > before.can || now.manages && !before.manages || is_longer
}

/// Notes what a new version of a list gave to whom. Whoever made it had everything before.
pub( super ) fn record(
	tx: &WriteTx ,
	origin: Origin ,
	what: Shared ,
	before: &[ Member ] ,
	list: Uuid ,
	action: Uuid ,
) -> Result<()> {
	let Some( ( _ , list ) ) = lists::find( tx , list )? else { return Ok( () ) };
	let gave = gave( &list , before , origin.account );
	if gave.is_empty() {
		return Ok( () );
	}
	let now = Timestamp::from_second( Timestamp::now().as_second() )?;
	let mut recorder = Recorder::new( origin , now );
	let done = LambdaCall { share: Some( Share { what , gave } ) , ..LambdaCall::default() };
	recorder.add( tx , Part::of_call( Uuid::random() , action , now ) , &Kept::Call( done ) )?;
	recorder.finish( tx )
}

fn gave( list: &List , before: &[ Member ] , by: Uuid ) -> Vec<Given> {
	let mut gave = Vec::new();
	for member in &list.members {
		let Some( who ) = member.who().filter( |who| *who != Who::Account( by ) ) else { continue };
		let old = before.iter().find( |old| old.who() == Some( who ) ).map( had );
		if old.is_none_or( |old| is_more( had( member ) , old ) ) {
			let is_group = matches!( who , Who::Group( _ ) );
			gave.push( Given { id: who.id() , is_group , before: old } );
		}
	}
	gave
}

/// What a share says for the shell. `collections` gives the name of a collection that the page
/// lists.
pub( super ) fn show(
	tx: &Tx ,
	share: &Share ,
	name_of: impl Fn( Uuid ) -> Option<String> ,
) -> Result<Json> {
	let gave = share.gave.iter().map( |one| {
		let before = one.before.map( |had| {
			Json::object( [
				( "can" , had.can.as_str().into() ) ,
				( "manages" , had.manages.into() ) ,
				( "until" , had.until.into() ) ,
			])
		});
		let kind = if one.is_group { "group" } else { "account" };
		Json::object( [ ( kind , one.id.into() ) , ( "before" , before.into() ) ] )
	});
	let gave = ( "gave" , Json::List( gave.collect() ) );
	Ok( match share.what {
		Shared::Group( group ) => Json::object( [ ( "group" , group.into() ) , gave ] ) ,
		Shared::Doc { collection , doc } => {
			let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection , doc ) )?;
			Json::object( [
				( "collection" , name_of( collection ).into() ) ,
				( "id" , meta.map( |meta| meta.id ).into() ) ,
				( "uuid" , doc.into() ) ,
				gave ,
			])
		}
	})
}

/// Whether an account may know of a share now.
pub( super ) fn may_know( sight: &Sight , tx: &Tx , share: &Share ) -> Result<bool> {
	Ok( match share.what {
		Shared::Group( group ) => sight.in_list( group )?.is_some() ,
		Shared::Doc { collection , doc } => {
			let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection , doc ) )?;
			meta.is_some_and( |meta| {
				!meta.is_gone_for_good() && rights( sight , &meta ).is_ok_and( |own| own.is_some() )
			})
		}
	})
}

/// What is left to do with what an action changed.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
enum Left {
	Possible ,
	/// It is about something that is not there any more.
	Nothing ,
	Refused ,
}

fn left( sight: &Sight , tx: &Tx , group: &Group ) -> Result<Left> {
	let may = |is_right: bool| if is_right { Left::Possible } else { Left::Refused };
	let can_change = |doc: Uuid| -> Result<bool> {
		let meta: Option<Meta> = tx.get( DOC_META , &doc_place( group.collection , doc ) )?;
		let own = meta.map( |meta| rights( sight , &meta ) ).transpose()?.flatten();
		Ok( own.is_some_and( |own| own.can == Can::Change ) )
	};
	Ok( match group.subject {
		Subject::Doc( doc ) => may( can_change( doc )? ) ,
		Subject::File( file ) => match attached::doc_of( tx , file )? {
			Some( doc ) => may( can_change( doc )? ) ,
			None => Left::Nothing ,
		} ,
		Subject::Schedule( _ ) => Left::Possible ,
		Subject::Call( _ ) => match group.share().map( |( _ , share )| share.what ) {
			None => Left::Possible ,
			Some( Shared::Group( id ) ) => match sight.in_list( id )? {
				Some( own ) => may( own.manages ) ,
				None => Left::Refused ,
			} ,
			Some( Shared::Doc { collection , doc } ) => {
				let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection , doc ) )?;
				let Some( meta ) = meta.filter( |meta| meta.gone.is_none() ) else {
					return Ok( Left::Nothing );
				};
				may( super::sharing::may_share( sight , &meta )? )
			}
		} ,
	})
}

/// Whether an account can still take back all of an action, and anything of it is left.
pub( super ) fn can_take( sight: &Sight , tx: &Tx , groups: &[ Group ] ) -> Result<bool> {
	let mut is_any = groups.is_empty();
	for group in groups {
		match left( sight , tx , group )? {
			Left::Refused => return Ok( false ) ,
			Left::Possible => is_any = true ,
			Left::Nothing => {}
		}
	}
	Ok( is_any )
}

/// The names of the collections that a page lists.
pub( super ) fn names_in<'a>(
	reach: &'a Reach ,
	all: &'a [ std::sync::Arc<Collection> ] ,
) -> impl Fn( Uuid ) -> Option<String> + 'a {
	|id| {
		let found = all.iter().find( |one| one.id == id )?;
		reach.collections.contains_key( &found.name ).then( || found.name.clone() )
	}
}
