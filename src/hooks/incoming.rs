//! Incoming webhooks: addresses of the host that other services send something to, and a lambda that
//! gets it. The settings of each are in the `config.yaml` of its instance, and its secret is in the
//! database. Whoever knows the address is nobody that the host knows, so a run reaches only what the
//! owner chose, and always has a sandbox of its own.

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;
use std::time::Duration;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use crate::actions::About;
use crate::backup::standing::Marks;
use crate::config::edit::New;
use crate::config::reader::Section;
use crate::docs::{ Allowed , Wanted , closed_among , right_for , show_right };
use crate::encryption::{ Uuid , hash_text , is_equal , random };
use crate::jobs::{ From , Start };
use crate::json::{ Json , Object };
use crate::log;
use crate::names;
use crate::people::{ Instance , People };
use crate::schedules::{ Alone , Does , Schedules };
use crate::store::{ HOOKS , Tx , WriteTx };
use crate::web::INCOMING_PREFIX as PREFIX;
use crate::wire::{ Access , Call , Failure , Input , Kind , Registry , Verb };

/// How many an instance can have.
const MOST: usize = 200;
const SECRET_SIZE: usize = 32;
/// How many jobs of one wait or run at once, and when the sender can come again.
const MOST_GOING: usize = 200;
const AFTER_BUSY: Duration = Duration::from_secs( 5 );
/// How long an old address still works if nothing else is said, and at most, in hours.
const USUAL_REST: u64 = 24;
const LONGEST_REST: u64 = 24 * 30;

const USUAL_RATE: u32 = 120;
const HIGHEST_RATE: u32 = 6000;
const USUAL_SIZE: u64 = 1_000_000;
/// The input of a lambda has it as text, which is longer.
pub const LARGEST_SIZE: u64 = 10_000_000;

/// The settings of one.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Hook {
	/// The full name.
	pub lambda: String ,
	pub account: Uuid ,
	pub app: Uuid ,
	pub collections: BTreeMap<String , Does> ,
	/// Whether the answer is that of the lambda.
	pub waits: bool ,
	pub per_minute: u32 ,
	/// In bytes.
	pub size: u64 ,
	pub is_off: bool ,
}

/// What the database has of one.
#[ derive( Clone , Serialize , Deserialize ) ]
struct Kept {
	name: String ,
	secret: String ,
	/// The one before, and until when it still works.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	old: Option<( String , Timestamp )> ,
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	right: Option<Allowed> ,
	/// When something came last.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	came: Option<Timestamp> ,
}

impl Kept {
	fn new( name: &str ) -> Self {
		Self { name: name.to_owned() , secret: new_secret() , old: None , right: None , came: None }
	}

	fn knows( &self , secret: &str , now: Timestamp ) -> bool {
		let is_old = self.old.as_ref().is_some_and( |( old , until )| {
			is_equal( old.as_bytes() , secret.as_bytes() ) && now < *until
		});
		is_equal( self.secret.as_bytes() , secret.as_bytes() ) || is_old
	}
}

fn new_secret() -> String {
	URL_SAFE_NO_PAD.encode( random::<SECRET_SIZE>() )
}

/// Reads one from the `config.yaml` of its instance.
pub( super ) fn read( one: &Section<'_> ) -> Hook {
	let id = |key: &str| {
		one.text( key , "" ).parse().unwrap_or_else( |_| {
			one.wrong( key , "is not an ID. Make the webhook on its screen" );
			Uuid( [ 0; 16 ] )
		})
	};
	let ( account , app , given ) = ( id( "account" ) , id( "app" ) , one.child( "collections" ) );
	let mut collections = BTreeMap::new();
	for ( name , _ ) in given.keys() {
		match Does::read( &given.text( name , "" ) ) {
			Some( does ) => drop( collections.insert( name.to_owned() , does ) ) ,
			None => given.wrong( name , "must be add, read or change" ) ,
		}
	}
	let lambda = one.text( "lambda" , "" );
	if lambda.is_empty() {
		one.wrong( "lambda" , "must be the full name of a lambda" );
	}
	let rate = one.number( "per_minute" , USUAL_RATE.into() , 1 , HIGHEST_RATE.into() );
	Hook {
		lambda ,
		account ,
		app ,
		collections ,
		waits: one.flag( "waits" , false ) ,
		per_minute: u32::try_from( rate ).unwrap_or( USUAL_RATE ) ,
		size: one.size( "size" , USUAL_SIZE , 1 , LARGEST_SIZE ) ,
		is_off: one.flag( "off" , false ) ,
	}
}

/// Whether less is allowed than when something came in: it is off or gone, for somebody else, or
/// reaches less.
fn is_less( now: Option<&Hook> , then: &Hook ) -> bool {
	let Some( now ) = now else { return true };
	let is_same = ( &now.lambda , now.account , now.app ) == ( &then.lambda , then.account , then.app );
	let does = |name: &String| now.collections.get( name );
	now.is_off || !is_same || then.collections.iter().any( |( name , had )| does( name ) < Some( had ) )
}

/// Whether a webhook still lets its lambdas do what a job that goes back to it could do.
pub( crate ) fn still_lets(
	instance: &Instance ,
	id: Uuid ,
	whose: ( Uuid , Uuid ) ,
	reached: &BTreeMap<String , Access> ,
) -> Result<bool> {
	let kept = instance.database.view( |tx| tx.get::<Kept>( HOOKS , id.as_bytes() ) )?;
	let hooks = instance.hooks();
	let hook = kept.and_then( |kept| hooks.get( &kept.name ) );
	Ok( hook.is_some_and( |hook| {
		let does = |name: &String| hook.collections.get( name ).map( |does| Access::from( *does ) );
		let has_all = reached.iter().all( |( name , had )| does( name ) >= Some( *had ) );
		!hook.is_off && ( hook.account , hook.app ) == whose && has_all
	}))
}

impl Hook {
	/// For the `config.yaml` of its instance.
	pub( crate ) fn settings( &self ) -> New {
		let plain = |text: String| New::Plain( text );
		let collections = self.collections.iter();
		let collections =
			collections.map( |( name , does )| ( name.clone() , plain( does.name().to_owned() ) ) );
		let all = [
			( "lambda" , New::Text( self.lambda.clone() ) ) ,
			( "account" , New::Text( self.account.to_string() ) ) ,
			( "app" , New::Text( self.app.to_string() ) ) ,
			( "collections" , New::Map( collections.collect() ) ) ,
			( "waits" , plain( self.waits.to_string() ) ) ,
			( "per_minute" , plain( self.per_minute.to_string() ) ) ,
			( "size" , plain( format!( "{}KB" , self.size.div_ceil( 1000 ) ) ) ) ,
			( "off" , plain( self.is_off.to_string() ) ) ,
		];
		New::Map( all.into_iter().map( |( key , value )| ( key.to_owned() , value ) ).collect() )
	}

	/// What its owner has to sign, if anything.
	fn wanted( &self , instance: &Instance , kept: &Kept ) -> Option<Wanted> {
		let right = kept.right?;
		let collections = closed_among( instance , self.account , &self.collections );
		Some( Wanted { right , name: self.lambda.clone() , collections } )
	}
}

fn find_named( tx: &Tx , name: &str ) -> Result<Option<( Uuid , Kept )>> {
	for ( place , kept ) in tx.all::<Kept>( HOOKS )? {
		if kept.name == name {
			return Ok( Some( ( Uuid::from_slice( &place )? , kept ) ) );
		}
	}
	Ok( None )
}

/// Each one with an address, and what stands for that and for what it reaches, for what a restore has
/// to know.
pub( crate ) fn standing( tx: &Tx , hooks: &BTreeMap<String , Hook> ) -> Result<Marks> {
	let mut found = Marks::new();
	for ( _ , kept ) in tx.all::<Kept>( HOOKS )? {
		let Some( hook ) = hooks.get( &kept.name ) else { continue };
		let reaches = ( &hook.lambda , hook.account , hook.app , &hook.collections );
		let what = ( &kept.secret , reaches , hook.is_off , hook.waits , hook.per_minute , hook.size );
		found.insert( kept.name , hash_text( &serde_json::to_string( &what )? ) );
	}
	Ok( found )
}

/// Removes the ones that are not among these. One that was changed gets an address that nobody has
/// yet, and is off until the owner looks at it.
pub( crate ) fn end_others( people: &People , instance: &Instance , standing: &Marks ) -> Result<usize> {
	let hooks = instance.hooks();
	let ended = instance.database.update( |tx| {
		let ( now , mut ended ) = ( self::standing( tx , &hooks )? , Vec::new() );
		for ( place , kept ) in tx.all::<Kept>( HOOKS )? {
			if standing.get( &kept.name ).is_none_or( |mark| now.get( &kept.name ) != Some( mark ) ) {
				tx.delete( HOOKS , &place )?;
				ended.push( kept.name );
			}
		}
		Ok( ended )
	})?;
	for name in &ended {
		let hook = hooks.get( name ).filter( |_| standing.contains_key( name ) );
		let hook = hook.map( |hook| Hook { is_off: true , ..hook.clone() } );
		people.write_hook( instance , name , hook )?;
	}
	Ok( ended.len() )
}

/// The rights that those of an account ask for.
pub( crate ) fn rights_of( tx: &Tx , instance: &Instance , account: Uuid ) -> Result<Vec<Wanted>> {
	let hooks = instance.hooks();
	let all = tx.all::<Kept>( HOOKS )?.into_iter();
	Ok( all
		.filter_map( |( _ , kept )| {
			let hook = hooks.get( &kept.name ).filter( |hook| hook.account == account )?;
			hook.wanted( instance , &kept )
		})
		.collect() )
}

/// One that somebody sent something to.
pub( crate ) struct Known {
	instance: Arc<Instance> ,
	pub id: Uuid ,
	name: String ,
	pub hook: Hook ,
	right: Option<Allowed> ,
}

/// What a lambda answers with, if somebody waits for that.
pub( crate ) struct Said {
	pub status: u16 ,
	pub kind: String ,
	pub body: String ,
}

/// The `hooks.*` verbs, and what runs when something comes in.
pub struct Incoming {
	schedules: Arc<Schedules> ,
	/// The address of the host.
	address: String ,
}

impl Incoming {
	#[ must_use ]
	pub fn new( schedules: Arc<Schedules> , address: String ) -> Arc<Self> {
		Arc::new( Self { schedules , address } )
	}

	/// Adds the verbs of this module. They are all for the owner.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		type Run = fn( &Incoming , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , Run ); 5 ] = [
			( "hooks.address" , false , Self::show_address ) ,
			( "hooks.list" , false , Self::list ) ,
			( "hooks.remove" , true , Self::remove ) ,
			( "hooks.renew" , true , Self::renew ) ,
			( "hooks.save" , true , Self::save ) ,
		];
		for ( name , changes , run ) in verbs {
			let all = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry.add( verb , move |call , input| {
				all.schedules.parts().people.check_owner( call )?;
				run( &all , call , input )
			});
		}
	}

	fn instance( &self , input: &Input ) -> Result<Arc<Instance>> {
		let none = || Failure::not_found( "There is no such instance." );
		let id: Uuid = input.text( "instance" )?.parse().map_err( |_| none() )?;
		Ok( self.schedules.parts().people.instance( id ).ok_or_else( none )? )
	}

	fn named<'a>( instance: &Instance , input: &'a Input ) -> Result<( &'a str , Hook )> {
		let name = input.text( "name" )?;
		let hook = instance.hooks().get( name ).cloned();
		Ok( ( name , hook.ok_or_else( || Failure::not_found( "There is no such webhook." ) )? ) )
	}

	fn show( &self , instance: &Instance , name: &str , hook: &Hook , kept: &Kept ) -> Result<Json> {
		let parts = self.schedules.parts();
		let does = hook.collections.iter();
		let does = does.map( |( name , does )| ( name.clone() , does.name().into() ) );
		let right = match hook.wanted( instance , kept ) {
			Some( wanted ) => {
				instance.database.view( |tx| show_right( tx , instance , hook.account , &wanted ) )?
			}
			None => Json::Null ,
		};
		let person = parts.people.member_in( hook.account ).map( |member| member.name );
		Ok( Json::object( [
			( "name" , name.into() ) ,
			( "instance" , instance.to_json() ) ,
			( "lambda" , hook.lambda.as_str().into() ) ,
			( "account" , hook.account.into() ) ,
			( "person" , person.unwrap_or_default().into() ) ,
			( "app" , hook.app.into() ) ,
			( "app_name" , parts.apps.name_of( hook.app ).into() ) ,
			( "collections" , Json::Object( does.collect() ) ) ,
			( "waits" , hook.waits.into() ) ,
			( "per_minute" , u64::from( hook.per_minute ).into() ) ,
			( "size" , hook.size.into() ) ,
			( "is_off" , hook.is_off.into() ) ,
			( "came_at" , kept.came.into() ) ,
			(
				"old_until" ,
				kept.old
					.as_ref()
					.map( |( _ , until )| *until )
					.filter( |until| *until > Timestamp::now() )
					.into() ,
			) ,
			( "right" , right ) ,
		]))
	}

	/// Those of every instance, or of one.
	fn list( &self , _: &Call , input: &Input ) -> Result<Json> {
		let all = match input.value( "instance" ) {
			Some( _ ) => vec![ self.instance( input )? ] ,
			None => self.schedules.parts().people.instances() ,
		};
		let mut items = Vec::new();
		for instance in all {
			for ( name , hook ) in instance.hooks().iter() {
				let ( _ , kept ) = self.kept( &instance , name , hook )?;
				items.push( self.show( &instance , name , hook , &kept )? );
			}
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// What the database has of one. The owner can have written the settings by hand, and then there
	/// is nothing yet.
	fn kept( &self , instance: &Instance , name: &str , hook: &Hook ) -> Result<( Uuid , Kept )> {
		if let Some( found ) = instance.database.view( |tx| find_named( tx , name ) )? {
			return Ok( found );
		}
		instance.database.update( |tx| self.keep( tx , instance , name , hook ) )
	}

	/// Saves what the database has of one after its settings changed.
	fn keep(
		&self ,
		tx: &WriteTx ,
		instance: &Instance ,
		name: &str ,
		hook: &Hook ,
	) -> Result<( Uuid , Kept )> {
		let ( id , before ) = match find_named( tx , name )? {
			Some( ( id , kept ) ) => ( id , kept ) ,
			None => ( Uuid::random() , Kept::new( name ) ) ,
		};
		// Without its lambda there is nothing to allow.
		let right = match self.schedules.parts().jobs.find_live( &hook.lambda ) {
			Ok( found ) => {
				let what = ( &*found.lambda , &hook.collections );
				right_for( tx , instance , hook.account , what , before.right )?
			}
			Err( _ ) => before.right ,
		};
		let kept = Kept { right , ..before };
		tx.put( HOOKS , id.as_bytes() , &kept )?;
		Ok( ( id , kept ) )
	}

	fn save( &self , call: &Call , input: &Input ) -> Result<Json> {
		let name = input.text( "name" )?;
		if !names::is_plain( name ) {
			let message = "Only a-z, 0-9, - and _ can be in a name.";
			return Err( Failure::bad_input( "name" , message ).into() );
		}
		let chosen = self.schedules.chosen_by( call , input )?;
		let instance = Arc::clone( &chosen.instance );
		let all = instance.hooks();
		if input.flag( "is_new" )? && all.contains_key( name ) {
			let message = "There is already a webhook with this name.";
			return Err( Failure::bad_input( "name" , message ).into() );
		}
		if !all.contains_key( name ) && all.len() >= MOST {
			let message = format!( "An instance can have {MOST} webhooks." );
			return Err( Failure::not_possible( &message ).into() );
		}
		let number = |key: &str , usual: u64 , most: u64| {
			let given = input.optional_number( key )?.unwrap_or( usual );
			if ( 1..=most ).contains( &given ) {
				return Ok( given );
			}
			Err( Failure::bad_input( key , &format!( "{key} can be 1 to {most}." ) ) )
		};
		let hook = Hook {
			lambda: chosen.lambda.called.clone() ,
			account: chosen.account ,
			app: chosen.app ,
			collections: chosen.collections ,
			waits: input.flag( "waits" )? ,
			per_minute: u32::try_from( number(
				"per_minute" ,
				USUAL_RATE.into() ,
				HIGHEST_RATE.into() ,
			)? )? ,
			size: number( "size" , USUAL_SIZE , LARGEST_SIZE )?.next_multiple_of( 1000 ) ,
			is_off: input.flag( "is_off" )? ,
		};
		self.schedules.parts().people.write_hook( &instance , name , Some( hook.clone() ) )?;
		let ( id , kept ) = instance.database.update( |tx| self.keep( tx , &instance , name , &hook ) )?;
		if all.get( name ).is_some_and( |before| is_less( Some( &hook ) , before ) ) {
			self.end_all( id )?;
		}
		self.show( &instance , name , &hook , &kept )
	}

	fn remove( &self , _: &Call , input: &Input ) -> Result<Json> {
		let instance = self.instance( input )?;
		let ( name , _ ) = Self::named( &instance , input )?;
		// First what lets anybody in.
		let id = instance.database.update( |tx| {
			let id = find_named( tx , name )?.map( |( id , _ )| id );
			if let Some( id ) = id {
				tx.delete( HOOKS , id.as_bytes() )?;
			}
			Ok( id )
		})?;
		self.schedules.parts().people.write_hook( &instance , name , None )?;
		if let Some( id ) = id {
			self.end_all( id )?;
		}
		Ok( Json::Null )
	}

	/// Ends what came in and has not ended, once less is allowed. An address that leaked can have
	/// left many of them. Nothing of what runs is saved after this.
	fn end_all( &self , id: Uuid ) -> Result<()> {
		self.schedules.parts().people.end_key( id )
	}

	/// Whether less is allowed now than when a request began.
	fn is_over( known: &Known ) -> bool {
		is_less( known.instance.hooks().get( &known.name ) , &known.hook )
	}

	fn show_address( &self , _: &Call , input: &Input ) -> Result<Json> {
		let instance = self.instance( input )?;
		let ( name , hook ) = Self::named( &instance , input )?;
		let ( id , kept ) = self.kept( &instance , name , &hook )?;
		Ok( self.address_of( id , &kept ) )
	}

	fn address_of( &self , id: Uuid , kept: &Kept ) -> Json {
		let address = format!( "{}{PREFIX}{id}.{}" , self.address , kept.secret );
		Json::object( [ ( "address" , address.into() ) ] )
	}

	/// Makes a new address. The old one goes on for as long as was asked for.
	fn renew( &self , _: &Call , input: &Input ) -> Result<Json> {
		let instance = self.instance( input )?;
		let ( name , hook ) = Self::named( &instance , input )?;
		let hours = input.optional_number( "hours" )?.unwrap_or( USUAL_REST );
		if hours > LONGEST_REST {
			let message = format!( "hours can be 0 to {LONGEST_REST}." );
			return Err( Failure::bad_input( "hours" , &message ).into() );
		}
		let ( id , _ ) = self.kept( &instance , name , &hook )?;
		let kept = instance.database.update( |tx| {
			let mut kept: Kept = tx.get( HOOKS , id.as_bytes() )?.context( "a webhook is gone" )?;
			let until = Timestamp::now() + SignedDuration::from_hours( i64::try_from( hours )? );
			let before = std::mem::replace( &mut kept.secret , new_secret() );
			kept.old = ( hours > 0 ).then_some( ( before , until ) );
			tx.put( HOOKS , id.as_bytes() , &kept )?;
			Ok( kept )
		})?;
		Ok( self.address_of( id , &kept ) )
	}

	/// Finds the one with an address: its ID, a dot, and its secret. One that is off, or whose
	/// account or app is gone, is not there.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn find( &self , address: &str ) -> Result<Option<Known>> {
		let Some( ( id , secret ) ) = address.split_once( '.' ) else { return Ok( None ) };
		let Ok( id ) = id.parse::<Uuid>() else { return Ok( None ) };
		for instance in self.schedules.parts().people.instances() {
			if instance.removed().is_some() {
				continue;
			}
			let found = instance.database.view( |tx| tx.get::<Kept>( HOOKS , id.as_bytes() ) )?;
			let Some( kept ) = found else { continue };
			if !kept.knows( secret , Timestamp::now() ) {
				return Ok( None );
			}
			let hook = instance.hooks().get( &kept.name ).filter( |hook| !hook.is_off ).cloned();
			let Some( hook ) = hook else { return Ok( None ) };
			if !self.schedules.is_open_for( hook.account , hook.app )? {
				return Ok( None );
			}
			return Ok( Some( Known { instance , id , name: kept.name , hook , right: kept.right } ) );
		}
		Ok( None )
	}

	/// The run that something leads to that came in.
	fn start_of<'a>( &self , known: &'a Known , input: &Json ) -> Start<'a> {
		let Known { instance , id , name , hook , right } = known;
		let action = Uuid::random();
		let reached = hook.collections.iter();
		let reached = reached.map( |( name , does )| ( name.clone() , Access::from( *does ) ) );
		let lambda = self.schedules.parts().jobs.find_live( &hook.lambda );
		let repo = lambda.map( |found| found.lambda.repo.clone() ).unwrap_or_default();
		Start {
			instance ,
			account: hook.account ,
			app: hook.app ,
			page: Uuid( [ 0; 16 ] ) ,
			lambda: &hook.lambda ,
			from: From::of( *id , ( name , &repo ) , &reached.collect() ) ,
			input: input.to_string() ,
			depth: 0 ,
			key: Some( *id ) ,
			alone: Some( Alone {
				id: *id ,
				depth: 0 ,
				is_hook: true ,
				right: right.map( |right| right.id ) ,
				by: None ,
			}) ,
			is_tight: true ,
			is_quiet: right.is_some() ,
			action ,
			within: About { part_of: Some( action ) , browser: name.clone() , ..About::default() }
				.cut() ,
		}
	}

	/// Saves what came in as a job. Once this gives nothing wrong, it runs, also after a crash.
	///
	/// # Errors
	///
	/// Those of the disk, or that too much waits already.
	pub( crate ) fn take( &self , known: &Known , input: &Json ) -> Result<()> {
		let jobs = &self.schedules.parts().jobs;
		if Self::is_over( known ) {
			return Err( Failure::not_found( "There is no such webhook." ).into() );
		}
		self.schedules.parts().people.check_from_outside()?;
		jobs.check_room( known.hook.account )?;
		// Whoever knows an address does not get the whole line, also if it is one of the owner.
		if jobs.going( known.id ) >= MOST_GOING {
			return Err( Failure::too_busy( AFTER_BUSY ).into() );
		}
		let prepared = jobs.prepare( self.start_of( known , input ) )?;
		known.instance.database.update( |tx| {
			Self::note( tx , known.id )?;
			prepared.save( tx )
		})?;
		jobs.enter( prepared );
		// Whoever turned it off meanwhile did not see this one.
		if Self::is_over( known ) {
			self.end_all( known.id )?;
		}
		Ok( () )
	}

	fn note( tx: &WriteTx , id: Uuid ) -> Result<()> {
		let Some( mut kept ) = tx.get::<Kept>( HOOKS , id.as_bytes() )? else { return Ok( () ) };
		kept.came = Some( Timestamp::now() );
		tx.put( HOOKS , id.as_bytes() , &kept )
	}

	/// Runs the lambda at once, and gives what it says.
	///
	/// # Errors
	///
	/// Those of the lambda, and all that can keep it from running.
	pub( crate ) fn ask( &self , known: &Known , input: &Json , ends: Timestamp ) -> Result<Said> {
		if Self::is_over( known ) {
			return Err( Failure::not_found( "There is no such webhook." ).into() );
		}
		self.schedules.parts().people.check_from_outside()?;
		if let Err( error ) = known.instance.database.update( |tx| Self::note( tx , known.id ) ) {
			log!( "[error] when a webhook came is not saved: {error:#}" );
		}
		let jobs = &self.schedules.parts().jobs;
		let given = jobs.call_alone( self.start_of( known , input ) , ends )?;
		read_said( &given ).ok_or_else( || {
			log!( "[hook] {} gave no answer that can be passed on" , known.hook.lambda );
			Failure::host_failed().into()
		})
	}
}

/// Reads what a lambda says. Everything in it can be left out.
fn read_said( given: &Json ) -> Option<Said> {
	let nothing = Object::new();
	let given = match given {
		Json::Null => &nothing ,
		Json::Object( given ) => given ,
		_ => return None ,
	};
	let known = BTreeSet::from( [ "status" , "type" , "body" ] );
	if given.keys().any( |key| !known.contains( key.as_str() ) ) {
		return None;
	}
	let status = match given.get( "status" ) {
		None => 200 ,
		Some( status @ Json::Number( _ ) ) => status.to_string().parse().ok()? ,
		Some( _ ) => return None ,
	};
	let text = |key: &str , usual: &str| match given.get( key ) {
		None => Some( usual.to_owned() ) ,
		Some( Json::Text( text ) ) => Some( text.clone() ) ,
		Some( _ ) => None ,
	};
	// A gateway in front of the host would take these for its own, and a redirect leads anywhere.
	let is_good = ( 200..600 ).contains( &status )
		&& !( 300..400 ).contains( &status )
		&& ![ 502 , 504 ].contains( &status );
	is_good.then_some( Said {
		status ,
		kind: text( "type" , "text/plain; charset=utf-8" )? ,
		body: text( "body" , "" )? ,
	})
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn only_some_answers_are_passed_on() {
		let read = |text: &str| {
			read_said( &Json::parse( text.as_bytes() ).unwrap() )
				.map( |said| ( said.status , said.body ) )
		};
		assert_eq!( read( "null" ) , Some( ( 200 , String::new() ) ) );
		assert_eq!( read( r#"{"status":404,"body":"x"}"# ) , Some( ( 404 , "x".to_owned() ) ) );
		for wrong in [
			r#"{"status":502}"# ,
			r#"{"status":504}"# ,
			r#"{"status":302}"# ,
			r#"{"status":101}"# ,
			r#"{"status":600}"# ,
			r#"{"status":"200"}"# ,
			r#"{"body":1}"# ,
			r#"{"headers":{}}"# ,
			"[]" ,
		] {
			assert_eq!( read( wrong ) , None , "{wrong}" );
		}
	}
}
