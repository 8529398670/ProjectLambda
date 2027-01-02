//! What the shell asks for about moves. The owner begins and ends them, and the browser that
//! carries asks for what waits for it.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;

use super::groups::GroupPreview;
use super::journal::{ BATCH , Carry , Carrying , Preview , SharedUnder };
use super::went::Went;
use crate::docs::carrying::Proofs;
use crate::docs::carrying::{ Left , Resigned };
use crate::docs::read_bytes;
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::lists::Under;
use crate::owner::read_id_of;
use crate::wire::{ Call , Failure , Input , Kind , Registry , Verb };

/// How much of the contents a browser gets at once.
pub( super ) const MOST_BYTES: usize = 4 * 1024 * 1024;

/// What goes in the activity log.
pub( crate ) const NOTED: [ &str; 18 ] = [
	"carry.start" ,
	"carry.stop" ,
	"carry.rest" ,
	"copies.offer" ,
	"copies.agree" ,
	"copies.refuse" ,
	"copies.switch" ,
	"merges.start" ,
	"merges.apart" ,
	"unions.start" ,
	"unions.give" ,
	"unions.refuse" ,
	"unions.take" ,
	"unions.part" ,
	"unions.return" ,
	"mirrors.offer" ,
	"mirrors.accept" ,
	"mirrors.end" ,
];

type Do = fn( &Arc<Carrying> , &Call , &Input ) -> Result<Json>;

const VERBS: [ ( &str , bool , Do ); 43 ] = [
	( "copies.list" , false , |carrying , call , _| carrying.offers( call ) ) ,
	( "copies.people" , false , |carrying , call , input| carrying.who_takes( call , input ) ) ,
	( "copies.part" , false , |carrying , call , input| carrying.read_part( call , input ) ) ,
	( "copies.put" , true , |carrying , call , input| carrying.put_part( call , input ) ) ,
	( "copies.ready" , true , |carrying , call , input| carrying.finish_offer( call , input ) ) ,
	( "copies.prepare" , true , |carrying , call , input| carrying.prepare_copy( call , input ) ) ,
	( "copies.sign" , true , |carrying , call , input| {
		carrying.sign_offer( call , input )?;
		Ok( Json::Null )
	}) ,
	( "copies.took" , true , |carrying , call , input| carrying.took( call , input ) ) ,
	( NOTED[ 3 ] , true , |carrying , call , input| {
		let ( answer , about ) = carrying.make_offer( call , input )?;
		carrying.people.note( call , NOTED[ 3 ] , &about )?;
		Ok( answer )
	}) ,
	( NOTED[ 4 ] , true , |carrying , call , input| {
		let name = carrying.agree_to_offer( call , input )?;
		carrying.people.note( call , NOTED[ 4 ] , &name )?;
		Ok( Json::Null )
	}) ,
	( NOTED[ 6 ] , true , |carrying , call , input| {
		check_owner( carrying , call )?;
		let name =
			carrying.people.set_mirrors( read_id_of( input , "account" )? , input.flag( "is_on" )? )?;
		carrying.people.note( call , NOTED[ 6 ] , &name )?;
		Ok( Json::Null )
	}) ,
	( NOTED[ 5 ] , true , |carrying , call , input| {
		let name = carrying.refuse_offer( call , input )?;
		carrying.people.note( call , NOTED[ 5 ] , &name )?;
		Ok( Json::Null )
	}) ,
	( "carry.due" , false , due ) ,
	( "carry.groups" , false , |carrying , call , input| {
		check_owner( carrying , call )?;
		carrying.groups( input )
	}) ,
	( "carry.list" , false , list ) ,
	( "carry.plan" , false , |carrying , call , input| {
		check_owner( carrying , call )?;
		if input.value( "group" ).is_some() {
			return Ok( carrying.preview_group( call , input )?.to_json() );
		}
		Ok( carrying.preview( call , input )?.to_json() )
	}) ,
	( "carry.put" , true , put ) ,
	( NOTED[ 0 ] , true , |carrying , call , input| {
		check_owner( carrying , call )?;
		let begin =
			if input.value( "group" ).is_some() { Carrying::start_group } else { Carrying::start };
		let ( id , name ) = begin( carrying , call , input )?;
		carrying.people.note( call , NOTED[ 0 ] , &name )?;
		Ok( Json::object( [ ( "id" , id.into() ) ] ) )
	}) ,
	( "carry.went" , false , went ) ,
	( NOTED[ 2 ] , true , |carrying , call , input| {
		check_owner( carrying , call )?;
		let id = read_id_of( input , "id" )?;
		let name = carrying.name_of( id )?;
		carrying.leave_rest( id )?;
		carrying.people.note( call , NOTED[ 2 ] , &name )?;
		Ok( Json::Null )
	}) ,
	( NOTED[ 1 ] , true , |carrying , call , input| {
		check_owner( carrying , call )?;
		let id = read_id_of( input , "id" )?;
		let name = carrying.name_of( id )?;
		carrying.stop( id )?;
		carrying.people.note( call , NOTED[ 1 ] , &name )?;
		Ok( Json::Null )
	}) ,
	( NOTED[ 8 ] , true , |carrying , call , input| {
		let name = carrying.take_apart( call , input )?;
		carrying.people.note( call , NOTED[ 8 ] , &name )?;
		Ok( Json::Null )
	}) ,
	( "merges.due" , false , |carrying , call , input| carrying.merge_due( call , input ) ) ,
	( "merges.list" , false , |carrying , call , _| {
		check_owner( carrying , call )?;
		carrying.merges()
	}) ,
	( "merges.plan" , false , |carrying , call , input| {
		check_owner( carrying , call )?;
		carrying.plan_merge( call , input )
	}) ,
	( "merges.put" , true , |carrying , call , input| {
		carrying.merge_put( call , input )?;
		Ok( Json::Null )
	}) ,
	( NOTED[ 7 ] , true , |carrying , call , input| {
		check_owner( carrying , call )?;
		let ( id , name ) = carrying.start_merge( call , input )?;
		carrying.people.note( call , NOTED[ 7 ] , &name )?;
		Ok( Json::object( [ ( "id" , id.into() ) ] ) )
	}) ,
	( "unions.list" , false , |carrying , call , _| carrying.unions( call ) ) ,
	( "unions.look" , false , |carrying , call , input| carrying.look_union( call , input ) ) ,
	( "unions.plan" , false , |carrying , call , input| {
		check_owner( carrying , call )?;
		carrying.plan_union( call , input )
	}) ,
	( NOTED[ 9 ] , true , |carrying , call , input| {
		check_owner( carrying , call )?;
		let ( id , name ) = carrying.start_union( call , input )?;
		carrying.people.note( call , NOTED[ 9 ] , &name )?;
		Ok( Json::object( [ ( "id" , id.into() ) ] ) )
	}) ,
	( NOTED[ 10 ] , true , |carrying , call , input| {
		let name = carrying.give_union( call , input )?;
		carrying.people.note( call , NOTED[ 10 ] , &name )?;
		Ok( Json::Null )
	}) ,
	( NOTED[ 11 ] , true , |carrying , call , input| {
		let name = carrying.refuse_union( call , input )?;
		carrying.people.note( call , NOTED[ 11 ] , &name )?;
		Ok( Json::Null )
	}) ,
	( NOTED[ 12 ] , true , |carrying , call , input| {
		let name = carrying.take_union( call , input )?;
		carrying.people.note( call , NOTED[ 12 ] , &name )?;
		Ok( Json::Null )
	}) ,
	( NOTED[ 13 ] , true , |carrying , call , input| {
		check_owner( carrying , call )?;
		let name = carrying.part_union( input )?;
		carrying.people.note( call , NOTED[ 13 ] , &name )?;
		Ok( Json::Null )
	}) ,
	( NOTED[ 14 ] , true , |carrying , call , input| {
		let name = carrying.return_union( call , input )?;
		carrying.people.note( call , NOTED[ 14 ] , &name )?;
		Ok( Json::Null )
	}) ,
	( "mirrors.list" , false , |carrying , call , _| carrying.mirrors( call ) ) ,
	( "mirrors.due" , false , |carrying , call , input| carrying.mirrors_due( call , input ) ) ,
	( "mirrors.ids" , false , |carrying , call , input| carrying.mirror_ids( call , input ) ) ,
	( "mirrors.people" , false , |carrying , call , input| carrying.who_mirrors( call , input ) ) ,
	( NOTED[ 15 ] , true , |carrying , call , input| {
		let ( answer , about ) = carrying.offer_mirror( call , input )?;
		carrying.people.note( call , NOTED[ 15 ] , &about )?;
		Ok( answer )
	}) ,
	( NOTED[ 16 ] , true , |carrying , call , input| {
		let ( answer , name ) = carrying.accept_mirror( call , input )?;
		carrying.people.note( call , NOTED[ 16 ] , &name )?;
		Ok( answer )
	}) ,
	( NOTED[ 17 ] , true , |carrying , call , input| {
		let ( left , name ) = carrying.end_mirror( call , input )?;
		carrying.people.note( call , NOTED[ 17 ] , &name )?;
		Ok( left )
	}) ,
];

fn check_owner( carrying: &Carrying , call: &Call ) -> Result<()> {
	if carrying.people.is_owner( call.signed_in()?.person )? {
		return Ok( () );
	}
	Err( Failure::not_allowed( "Only the owner can do that." ).into() )
}

fn left_to_json( left: Left ) -> [ ( &'static str , Json ); 2 ] {
	[ ( "host" , left.host.into() ) , ( "browser" , left.browser.into() ) ]
}

fn docs_to_json( docs: &BTreeMap<Uuid , ( String , Left )> ) -> Json {
	let docs = docs.values().map( |( name , left )| {
		let name = [ ( "collection" , name.as_str().into() ) ];
		Json::object( name.into_iter().chain( left_to_json( *left ) ) )
	});
	Json::List( docs.collect() )
}

fn names_to_json( names: &[ String ] ) -> Json {
	Json::List( names.iter().map( |name| name.as_str().into() ).collect() )
}

impl GroupPreview {
	fn to_json( &self ) -> Json {
		let members = self.members.iter().map( |one| {
			Json::object( [
				( "account" , one.account.into() ) ,
				( "name" , one.name.as_str().into() ) ,
				( "place" , one.place.as_str().into() ) ,
				( "is_there" , one.there.is_some().into() ) ,
			])
		});
		Json::object( [
			( "group" , self.group.into() ) ,
			( "name" , self.name.as_str().into() ) ,
			( "from" , self.from.into() ) ,
			( "to" , self.to.into() ) ,
			( "into" , self.into.into() ) ,
			( "members" , Json::List( members.collect() ) ) ,
			( "docs" , docs_to_json( &self.docs ) ) ,
			( "missing" , names_to_json( &self.missing ) ) ,
			( "apps" , names_to_json( &self.apps ) ) ,
			( "shared" , self.shared.into() ) ,
			( "preview" , self.hash.as_str().into() ) ,
		])
	}
}

impl Preview {
	fn to_json( &self ) -> Json {
		let what = |one: &SharedUnder| match &one.list {
			id if self.goes.contains( id ) => "go" ,
			id if self.copies.contains( id ) => "copy" ,
			_ => "stay" ,
		};
		let shared = self.shared.iter().map( |one| {
			Json::object( [
				( "list" , one.list.into() ) ,
				( "collection" , one.collection.as_str().into() ) ,
				( "docs" , one.docs.into() ) ,
				( "names" , names_to_json( &one.names ) ) ,
				( "group" , one.group.clone().into() ) ,
				( "with" , names_to_json( &one.with ) ) ,
				( "what" , what( one ).into() ) ,
			])
		});
		Json::object( [
			( "account" , self.mover.account.into() ) ,
			( "person" , self.mover.person.into() ) ,
			( "name" , self.mover.name.as_str().into() ) ,
			( "from" , self.mover.from.into() ) ,
			( "to" , self.mover.to.into() ) ,
			( "into" , self.into.into() ) ,
			( "is_new" , self.mover.there.is_none().into() ) ,
			( "role" , self.mover.role.as_str().into() ) ,
			( "docs" , docs_to_json( &self.docs ) ) ,
			( "missing" , names_to_json( &self.missing ) ) ,
			( "schedules" , self.schedules.into() ) ,
			( "shared" , Json::List( shared.collect() ) ) ,
			( "went" , self.went.clone() ) ,
			( "preview" , self.hash.as_str().into() ) ,
		])
	}
}

fn list( carrying: &Arc<Carrying> , call: &Call , _: &Input ) -> Result<Json> {
	let person = call.signed_in()?.person;
	let is_owner = carrying.people.is_owner( person )?;
	let mut items = Vec::new();
	for ( id , carry , left , needs_signature ) in carrying.list()? {
		// Whose docs they are sees that one too, as their browser can carry them.
		let manager = carrying.manager_of( &carry , person )?;
		if !is_owner
			&& manager.is_none()
			&& !carrying.people.has_account( person , &[ carry.account , carry.into ] )?
		{
			continue;
		}
		let awaits_copies = carrying.awaits_copies( &carry )?;
		let parts = [
			( "id" , id.into() ) ,
			( "state" , carry.state.name().into() ) ,
			( "name" , carry.name.into() ) ,
			( "account" , carry.account.into() ) ,
			( "into" , carry.into.into() ) ,
			( "is_group" , carry.group.is_some().into() ) ,
			( "carrier" , manager.map( |( old , _ )| old ).into() ) ,
			( "from" , carry.from.into() ) ,
			( "to" , carry.to.into() ) ,
			( "at" , carry.at.into() ) ,
			( "problem" , carry.problem.into() ) ,
			( "needs_signature" , needs_signature.into() ) ,
			( "awaits_copies" , awaits_copies.into() ) ,
		];
		items.push( Json::object( parts.into_iter().chain( left_to_json( left ) ) ) );
	}
	Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
}

fn went( carrying: &Arc<Carrying> , call: &Call , input: &Input ) -> Result<Json> {
	let account = read_id_of( input , "account" )?;
	let found = carrying.went( call.signed_in()?.person , account )?;
	let found = found.ok_or_else( || Failure::not_found( "This account went nowhere." ) )?;
	let pairs = found.collections.iter().map( |( old , new )| ( old.to_string() , ( *new ).into() ) );
	let renamed = found.renamed.into_iter().map( |( collection , was , now )| {
		Json::object( [
			( "collection" , collection.into() ) ,
			( "was" , was.into() ) ,
			( "now" , now.into() ) ,
		])
	});
	Ok( Json::object( [
		( "account" , found.account.into() ) ,
		( "instance" , found.instance.into() ) ,
		( "collections" , Json::Object( pairs.collect() ) ) ,
		( "renamed" , Json::List( renamed.collect() ) ) ,
	]))
}

/// The move of an input, if the caller may carry it: the owner, or whose docs they are.
fn carried( carrying: &Carrying , call: &Call , input: &Input ) -> Result<( Uuid , Carry )> {
	let id = read_id_of( input , "id" )?;
	let person = call.signed_in()?.person;
	let carry = carrying.find( id )?;
	let may = carrying.people.is_owner( person )?
		|| carrying.manager_of( &carry , person )?.is_some()
		|| carrying.people.has_account( person , &[ carry.account , carry.into ] )?;
	if may { Ok( ( id , carry ) ) } else { Err( Failure::not_found( "There is no such move." ).into() ) }
}

fn due( carrying: &Arc<Carrying> , call: &Call , input: &Input ) -> Result<Json> {
	let ( id , carry ) = carried( carrying , call , input )?;
	let ( old , new ) = match &carry.group {
		Some( _ ) => {
			let found = carrying.manager_of( &carry , call.signed_in()?.person )?;
			found.ok_or_else( || {
				Failure::not_allowed( "Only somebody who manages the group can." )
			})?
		}
		None => ( carry.account , carry.into ) ,
	};
	let without = input.optional_list( "without" )?.unwrap_or_default();
	let read = |one: &Json| match one {
		Json::Text( id ) => id.parse().ok() ,
		_ => None ,
	};
	let without = without.iter().filter_map( read ).collect();
	let ( carry , docs ) = carrying.due( id , &without )?;
	let mut proofs = Proofs::default();
	let ( mut items , mut bytes ) = ( Vec::new() , 0 );
	for ( collection , doc ) in docs {
		let to = carry.collections.get( &collection ).copied();
		let Some( ( item , size ) ) = carrying.show_due( &carry , ( collection , doc ) , &mut proofs )?
		else {
			continue;
		};
		if !items.is_empty() && bytes + size > MOST_BYTES {
			break;
		}
		bytes += size;
		items.push( Json::object( [
			( "collection" , collection.into() ) ,
			( "to" , to.into() ) ,
			( "id" , carrying.id_there( id , &carry , ( collection , doc ) )?.into() ) ,
			( "doc" , item ) ,
		]));
	}
	let parts = [
		( "instance" , carry.to.into() ) ,
		( "account" , new.into() ) ,
		( "group" , carrying.show_group( &carry )?.into() ) ,
		( "from" , Json::object( [ ( "instance" , carry.from.into() ) , ( "account" , old.into() ) ] ) ) ,
		( "needs_keys" , carry.new.as_ref().is_some_and( |new| !new.has_keys() ).into() ) ,
		( "needs_signature" , ( !carry.is_signed() ).into() ) ,
		( "went" , Json::List( carry.went.iter().map( Went::to_json ).collect() ) ) ,
		( "items" , Json::List( items ) ) ,
	];
	Ok( Json::object( parts.into_iter().chain( carrying.show_proofs( &carry , &proofs )? ) ) )
}

fn read_under( list: &Object ) -> Result<Under> {
	let list = Input::from( list.clone() );
	Ok( Under {
		list: read_id_of( &list , "id" )? ,
		number: list.optional_number( "number" )?.unwrap_or_default() ,
		secret: list.optional_number( "secret" )?.unwrap_or_default() ,
	})
}

/// Reads docs as a browser signed them again.
pub( super ) fn read_resigned( input: &Input ) -> Result<Vec<Resigned>> {
	let sent = input.objects( "docs" )?;
	if sent.len() > BATCH {
		return Err( Failure::bad_input( "docs" , &format!( "At most {BATCH} at once." ) ).into() );
	}
	let read = |one: &Input| -> Result<Resigned> {
		let files_keys = one.optional_text( "files_keys" )?.is_some();
		Ok( Resigned {
			doc: read_id_of( one , "uuid" )? ,
			collection: read_id_of( one , "collection" )? ,
			revision: one.optional_number( "revision" )?.unwrap_or( 0 ) ,
			account: read_id_of( one , "account" )? ,
			key_number: one.optional_number( "key_number" )?.unwrap_or( 1 ) ,
			key: read_bytes( one , "key" )? ,
			files_keys: files_keys.then( || read_bytes( one , "files_keys" ) ).transpose()? ,
			signature: read_bytes( one , "signature" )? ,
			list: one.optional_object( "list" )?.map( read_under ).transpose()? ,
		})
	};
	sent.iter().map( read ).collect()
}

fn put( carrying: &Arc<Carrying> , call: &Call , input: &Input ) -> Result<Json> {
	let ( id , _ ) = carried( carrying , call , input )?;
	if [ "went" , "keys" , "group" ].iter().any( |name| input.value( name ).is_some() ) {
		carrying.sign( id , call.signed_in()?.person , input )?;
	}
	if input.value( "docs" ).is_none() {
		return Ok( Json::Null );
	}
	let docs = read_resigned( input )?;
	carrying.put( id , &docs )?;
	Ok( Json::Null )
}

impl Carrying {
	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		for ( name , changes , run ) in VERBS {
			let carrying = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &carrying , call , input ) );
		}
		// Its answer has the bytes beside it.
		let carrying = Arc::clone( self );
		let verb = Verb {
			name: "copies.file" ,
			callers: &[ Kind::Session ] ,
			changes: false ,
			before_setup: false ,
		};
		registry.add( verb , move |call , input| carrying.read_offered_file( call , input ) );
		let carrying = Arc::clone( self );
		let verb = Verb {
			name: "mirrors.file" ,
			callers: &[ Kind::Session ] ,
			changes: false ,
			before_setup: false ,
		};
		registry.add( verb , move |call , input| carrying.read_mirrored_file( call , input ) );
	}
}
