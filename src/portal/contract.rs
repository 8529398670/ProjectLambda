//! What the portal asks over HTTP, and the answers in the words of its contract.

use anyhow::{ Context as _ , Result };
use jiff::{ SignedDuration , Timestamp };

use super::{ KEY , LINK_LASTS , Portal , Record , SCOPE , their };
use crate::COMMIT;
use crate::json::Json;
use crate::keys::Credential;
use crate::store::PORTAL;

const CONTRACT: u64 = 4;
/// What depends on other accounts is not in here, because there are none.
const CAPABILITIES: [ &str; 5 ] =
	[ "service_accounts" , "key_grants" , "error_codes" , "key_rotation" , "owner_sign_in" ];
const NAME: &str = "ProjectPortal";
/// The contract counts accounts, and there are always these two.
const OWNER: u64 = 1;
const SERVICE: u64 = 2;

/// One request of the portal.
#[ derive( Clone , Copy , Debug ) ]
pub struct Asked<'a> {
	pub is_post: bool ,
	pub path: &'a str ,
	/// What is after the `?`.
	pub query: &'a str ,
	pub key: Option<&'a str> ,
}

/// A status and what goes with it.
type Answer = ( u16 , Json );

/// Every refusal has a code of the contract.
pub( crate ) fn refused( status: u16 , code: &str , error: &str ) -> Answer {
	( status , Json::object( [ ( "error" , error.into() ) , ( "code" , code.into() ) ] ) )
}

fn unknown_key() -> Answer {
	refused( 401 , "not_authenticated" , "This key does not work here." )
}

impl Portal {
	/// Answers the portal.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn answer( &self , asked: Asked<'_> ) -> Result<Answer> {
		if !asked.is_post && asked.path == "/api/health" {
			return Ok( ( 200 , Json::object( [ ( "ok" , true.into() ) ] ) ) );
		}
		let key = asked.key.unwrap_or_default();
		let Some( record ) = self.people.database().view( |tx| Self::find( tx , key ) )? else {
			return Ok( unknown_key() );
		};
		match ( asked.is_post , asked.path ) {
			( false , "/api/me" ) => Ok( ( 200 , me( &record ) ) ) ,
			( false , "/api/admin/users" ) => self.accounts( &record , asked.query ) ,
			( true , "/api/keys/self/rotate" ) => self.rotate( key ) ,
			( true , "/api/portal/owner-login-link" ) => self.owner_link( key ) ,
			_ => Ok( refused( 404 , "not_found" , "There is nothing here." ) ) ,
		}
	}

	fn accounts( &self , record: &Record , query: &str ) -> Result<Answer> {
		let name = self.people.owner_name()?.context( "there is no owner" )?;
		let row = |id: u64 , name: &str , kind: &str , made: Option<Timestamp>| {
			Json::object( [
				( "id" , id.into() ) ,
				( "display_name" , name.into() ) ,
				( "role" , "admin".into() ) ,
				( "kind" , kind.into() ) ,
				( "owner" , ( id == OWNER ).into() ) ,
				( "disabled" , false.into() ) ,
				( "expired" , false.into() ) ,
				( "expires_at" , Json::Null ) ,
				( "created_at" , made.into() ) ,
				( "login_link" , Json::Null ) ,
			] )
		};
		let all = [
			( &*name , row( OWNER , &name , "person" , None ) ) ,
			( NAME , row( SERVICE , NAME , "service" , Some( record.made ) ) ) ,
		];
		let wanted = value_in( query , "q" ).unwrap_or_default().to_lowercase();
		let all: Vec<_> = all
			.into_iter()
			.filter( |( name , _ )| name.to_lowercase().contains( &wanted ) )
			.map( |( _ , row )| row )
			.collect();
		let number = |name| value_in( query , name ).and_then( |text| text.parse::<usize>().ok() );
		let ( from , most ) = ( number( "offset" ).unwrap_or( 0 ) , number( "limit" ).unwrap_or( 100 ) );
		let ( total , most ) = ( all.len() , most.max( 1 ) );
		let rest = from.saturating_add( most );
		let next = ( rest < total ).then_some( rest as u64 );
		let shown = all.into_iter().skip( from ).take( most ).collect();
		Ok( (
			200 ,
			Json::object( [
				( "users" , Json::List( shown ) ) ,
				( "next" , next.into() ) ,
				( "total" , ( total as u64 ).into() ) ,
			] ) ,
		) )
	}

	/// Gives the key another secret. All else about it stays, also when it ends.
	fn rotate( &self , key: &str ) -> Result<Answer> {
		self.people.database().update( |tx| {
			// Read again, because another request can have changed it in between.
			let Some( mut record ) = Self::find( tx , key )? else { return Ok( unknown_key() ) };
			let credential = Credential::with_id( SCOPE , record.id );
			record.hash = credential.hash();
			tx.put( PORTAL , KEY , &record )?;
			Ok( ( 200 , Json::object( [ ( "credential" , credential.reveal().into() ) ] ) ) )
		} )
	}

	fn owner_link( &self , key: &str ) -> Result<Answer> {
		let is_off = || {
			let error = "The owner has not let the portal sign them in. The Host screen has a switch for it.";
			refused( 403 , "forbidden" , error )
		};
		let made = self.people.database().update( |tx| {
			let Some( mut record ) = Self::find( tx , key )? else { return Ok( Err( unknown_key() ) ) };
			if !record.lets_in {
				return Ok( Err( is_off() ) );
			}
			let Some( ( id , link ) ) = self.people.short_owner_link( tx , LINK_LASTS )? else {
				return Ok( Err( is_off() ) );
			};
			their::keep_those_left( tx , &mut record.links , &mut record.sessions )?;
			record.links.push( id );
			tx.put( PORTAL , KEY , &record )?;
			Ok( Ok( link ) )
		} )?;
		let link = match made {
			Ok( link ) => link ,
			Err( refused ) => return Ok( refused ) ,
		};
		let ( _ , secret ) = link.address.split_once( '#' ).context( "a link without a secret" )?;
		let left = link.ends.duration_since( Timestamp::now() ).max( SignedDuration::ZERO );
		Ok( (
			200 ,
			Json::object( [
				( "user_id" , OWNER.into() ) ,
				// The contract wants this start. What is after the # is never sent to a server.
				( "login_path" , format!( "{}#{secret}" , crate::web::PORTAL_SIGN_IN ).into() ) ,
				( "expires_at" , link.ends.into() ) ,
				( "expires_in_seconds" , left.as_secs().unsigned_abs().into() ) ,
				( "max_uses" , 1_u64.into() ) ,
				( "unlimited" , false.into() ) ,
			] ) ,
		) )
	}
}

/// Who the portal is here.
fn me( record: &Record ) -> Json {
	let capabilities: Vec<Json> = CAPABILITIES.iter().map( |one| ( *one ).into() ).collect();
	Json::object( [
		( "id" , SERVICE.into() ) ,
		( "display_name" , NAME.into() ) ,
		( "role" , "admin".into() ) ,
		( "kind" , "service".into() ) ,
		( "owner" , false.into() ) ,
		( "is_owner" , false.into() ) ,
		( "api_key_name" , NAME.into() ) ,
		( "version" , COMMIT.into() ) ,
		( "contract" , CONTRACT.into() ) ,
		( "capabilities" , Json::List( capabilities ) ) ,
		(
			"key" ,
			Json::object( [
				( "id" , record.id.into() ) ,
				( "name" , NAME.into() ) ,
				( "role" , "admin".into() ) ,
				// The contract gives this right to every key of a portal. There is no other
				// account to make keys for, so `key_minting` is not among the capabilities.
				( "may_mint_keys" , true.into() ) ,
				( "may_sign_in" , false.into() ) ,
				( "expires_at" , record.ends.into() ) ,
			] ) ,
		) ,
	] )
}

/// One value of a query, with `%20` and `+` turned back.
fn value_in( query: &str , name: &str ) -> Option<String> {
	let value = query
		.split( '&' )
		.find_map( |part| part.split_once( '=' ).filter( |( found , _ )| *found == name ) )?
		.1;
	crate::web::decode( &value.replace( '+' , " " ) )
}
