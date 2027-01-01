//! What the shell asks for about moves. The owner begins and ends them, and the browser that
//! carries asks for what waits for it.

use std::sync::Arc;

use anyhow::Result;

use super::journal::{ BATCH , Carry , Carrying , Preview };
use super::went::Went;
use crate::docs::carrying::Proofs;
use crate::docs::carrying::{ Left , Resigned };
use crate::docs::read_bytes;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::owner::read_id_of;
use crate::wire::{ Call , Failure , Input , Kind , Registry , Verb };

/// How much of the contents a browser gets at once.
const MOST_BYTES: usize = 4 * 1024 * 1024;

/// What goes in the activity log.
pub( crate ) const NOTED: [ &str; 3 ] = [ "carry.start" , "carry.stop" , "carry.rest" ];

type Do = fn( &Arc<Carrying> , &Call , &Input ) -> Result<Json>;

const VERBS: [ ( &str , bool , Do ); 8 ] = [
	( "carry.due" , false , due ) ,
	( "carry.list" , false , list ) ,
	( "carry.plan" , false , |carrying , call , input| {
		check_owner( carrying , call )?;
		Ok( carrying.preview( call , input )?.to_json() )
	}) ,
	( "carry.put" , true , put ) ,
	( NOTED[ 0 ] , true , |carrying , call , input| {
		check_owner( carrying , call )?;
		let ( id , name ) = carrying.start( call , input )?;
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

impl Preview {
	fn to_json( &self ) -> Json {
		let docs = self.docs.values().map( |( name , left )| {
			let name = [ ( "collection" , name.as_str().into() ) ];
			Json::object( name.into_iter().chain( left_to_json( *left ) ) )
		});
		let missing = self.missing.iter().map( |name| name.as_str().into() );
		Json::object( [
			( "account" , self.mover.account.into() ) ,
			( "person" , self.mover.person.into() ) ,
			( "name" , self.mover.name.as_str().into() ) ,
			( "from" , self.mover.from.into() ) ,
			( "to" , self.mover.to.into() ) ,
			( "into" , self.into.into() ) ,
			( "is_new" , self.mover.there.is_none().into() ) ,
			( "role" , self.mover.role.as_str().into() ) ,
			( "docs" , Json::List( docs.collect() ) ) ,
			( "missing" , Json::List( missing.collect() ) ) ,
			( "stay" , self.stay.into() ) ,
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
		if !is_owner && !carrying.people.has_account( person , &[ carry.account , carry.into ] )? {
			continue;
		}
		let parts = [
			( "id" , id.into() ) ,
			( "state" , carry.state.name().into() ) ,
			( "name" , carry.name.into() ) ,
			( "account" , carry.account.into() ) ,
			( "into" , carry.into.into() ) ,
			( "from" , carry.from.into() ) ,
			( "to" , carry.to.into() ) ,
			( "at" , carry.at.into() ) ,
			( "problem" , carry.problem.into() ) ,
			( "needs_signature" , needs_signature.into() ) ,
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
		|| carrying.people.has_account( person , &[ carry.account , carry.into ] )?;
	if may { Ok( ( id , carry ) ) } else { Err( Failure::not_found( "There is no such move." ).into() ) }
}

fn due( carrying: &Arc<Carrying> , call: &Call , input: &Input ) -> Result<Json> {
	let ( id , _ ) = carried( carrying , call , input )?;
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
		( "account" , carry.into.into() ) ,
		(
			"from" ,
			Json::object( [ ( "instance" , carry.from.into() ) , ( "account" , carry.account.into() ) ] ) ,
		) ,
		( "needs_keys" , carry.new.as_ref().is_some_and( |new| !new.has_keys() ).into() ) ,
		( "needs_signature" , ( !carry.is_signed() ).into() ) ,
		( "went" , Json::List( carry.went.iter().map( Went::to_json ).collect() ) ) ,
		( "items" , Json::List( items ) ) ,
	];
	Ok( Json::object( parts.into_iter().chain( carrying.show_proofs( &carry , &proofs )? ) ) )
}

fn put( carrying: &Arc<Carrying> , call: &Call , input: &Input ) -> Result<Json> {
	let ( id , _ ) = carried( carrying , call , input )?;
	if input.value( "went" ).is_some() || input.value( "keys" ).is_some() {
		carrying.sign( id , input )?;
	}
	if input.value( "docs" ).is_none() {
		return Ok( Json::Null );
	}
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
			list: None ,
		})
	};
	let docs: Vec<_> = sent.iter().map( read ).collect::<Result<_>>()?;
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
	}
}
