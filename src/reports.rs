//! Reports of problems. What is in one was seen by whoever sent it before it left the browser, and
//! the host adds nothing to it. The admins of the instance read them, and the owner.

use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Weak };
use std::thread;
use std::time::Duration;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use crate::apps::Apps;
use crate::docs::read_bytes;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::log::caught;
use crate::notices::{ Notice , Way , leave };
use crate::owner::{ read_id , read_id_of };
use crate::people::{ People , Rank };
use crate::store::{ REPORT_PICTURES , REPORTS , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input , Kind , Registry , Verb };

/// What goes into the activity log.
pub( crate ) const NOTED: [ &str; 1 ] = [ "reports.answer" ];

/// How often it looks for old ones.
const EVERY: Duration = Duration::from_secs( 60 * 60 );
/// How long the parts of one can be, in characters.
const LONGEST: usize = 4000;
const LONGEST_PART: usize = 1000;
const LONGEST_LINK: usize = 2000;
/// How many errors and versions it can have.
const MOST_PARTS: usize = 20;
/// How many answers.
const MOST_ANSWERS: usize = 50;
/// How large a picture can be, in bytes.
const LARGEST_PICTURE: usize = 1_000_000;
/// How many somebody can send in a day.
const A_DAY: usize = 20;

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Report {
	person: Uuid ,
	instance: Uuid ,
	at: Timestamp ,
	message: String ,
	#[ serde( default ) ]
	app: Option<Uuid> ,
	#[ serde( default ) ]
	link: String ,
	#[ serde( default ) ]
	browser: String ,
	/// The names of the page and its lambdas, each with its version.
	#[ serde( default ) ]
	versions: Vec<String> ,
	#[ serde( default ) ]
	errors: Vec<Seen> ,
	#[ serde( default ) ]
	has_picture: bool ,
	#[ serde( default ) ]
	answers: Vec<Answer> ,
	#[ serde( default ) ]
	closed: Option<Timestamp> ,
}

/// An error that the browser of the person had before.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Seen {
	code: String ,
	request: Option<Uuid> ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Answer {
	by: String ,
	at: Timestamp ,
	text: String ,
}

pub struct Reports {
	people: Arc<People> ,
	apps: Arc<Apps> ,
	/// How long one is kept after it was closed.
	keep: Duration ,
}

fn all_reports( tx: &Tx ) -> Result<Vec<( Uuid , Report )>> {
	let all = tx.all::<Report>( REPORTS )?.into_iter();
	all.map( |( place , one )| Ok( ( Uuid::from_slice( &place )? , one ) ) ).collect()
}

fn delete( tx: &WriteTx , id: Uuid ) -> Result<()> {
	tx.delete( REPORTS , &id.0 )?;
	tx.delete( REPORT_PICTURES , &id.0 )
}

/// Forgets what a person sent, once they are gone.
pub( crate ) fn forget_person( tx: &WriteTx , person: Uuid ) -> Result<()> {
	for ( id , report ) in all_reports( tx )? {
		if report.person == person {
			delete( tx , id )?;
		}
	}
	Ok( () )
}

/// Forgets what was sent in an instance.
pub( crate ) fn purge( tx: &WriteTx , instance: Uuid ) -> Result<()> {
	for ( id , report ) in all_reports( tx )? {
		if report.instance == instance {
			delete( tx , id )?;
		}
	}
	Ok( () )
}

fn read_text( input: &Input , name: &str , longest: usize ) -> Result<String , Failure> {
	let text = input.optional_text( name )?.unwrap_or_default().trim();
	check_length( name , text , longest )?;
	Ok( text.to_owned() )
}

fn check_length( name: &str , text: &str , longest: usize ) -> Result<() , Failure> {
	if text.chars().count() > longest {
		let problem = format!( "{name} can have {longest} characters." );
		return Err( Failure::bad_input( name , &problem ) );
	}
	Ok( () )
}

/// Reads a list of texts, each of which is a code and a request ID, or a name and a version.
fn read_list( input: &Input , name: &str ) -> Result<Vec<String> , Failure> {
	let texts = input.optional_texts( name )?.unwrap_or_default();
	if texts.len() > MOST_PARTS {
		return Err( Failure::bad_input( name , &format!( "{name} can have {MOST_PARTS} parts." ) ) );
	}
	for text in &texts {
		check_length( name , text , 300 )?;
	}
	Ok( texts.into_iter().map( |text| text.to_string() ).collect() )
}

fn read_picture( input: &Input ) -> Result<Option<Vec<u8>> , Failure> {
	if input.value( "picture" ).is_none() {
		return Ok( None );
	}
	let bytes = read_bytes( input , "picture" )?;
	if bytes.len() > LARGEST_PICTURE {
		return Err( Failure::too_big( LARGEST_PICTURE as u64 , bytes.len() as u64 ) );
	}
	if !bytes.starts_with( &[ 0xff , 0xd8 , 0xff ] ) {
		return Err( Failure::bad_input( "picture" , "picture must be a JPEG." ) );
	}
	Ok( Some( bytes ) )
}

impl Reports {
	#[ must_use ]
	pub fn new( people: Arc<People> , apps: Arc<Apps> , keep: Duration ) -> Arc<Self> {
		Arc::new( Self { people , apps , keep } )
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		type Run = fn( &Reports , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , Run ); 4 ] = [
			( "reports.answer" , true , Self::answer ) ,
			( "reports.list" , false , Self::list ) ,
			( "reports.picture" , false , Self::picture ) ,
			( "reports.send" , true , Self::send ) ,
		];
		for ( name , changes , run ) in verbs {
			let reports = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &reports , call , input ) );
		}
	}

	/// Drops old ones from now on, until what this gives is dropped.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn start( self: &Arc<Self> ) -> Result<SyncSender<()>> {
		let ( going , gone ) = sync_channel( 0 );
		let weak: Weak<Self> = Arc::downgrade( self );
		thread::Builder::new().name( "reports".to_owned() ).spawn( move || {
			loop {
				let Some( reports ) = weak.upgrade() else { return };
				if let Err( error ) = caught( || reports.drop_old( Timestamp::now() ) ) {
					log!( "[error] old reports: {error:#}" );
				}
				drop( reports );
				if gone.recv_timeout( EVERY ) != Err( RecvTimeoutError::Timeout ) {
					return;
				}
			}
		})?;
		Ok( going )
	}

	pub( crate ) fn drop_old( &self , now: Timestamp ) -> Result<()> {
		let keep = SignedDuration::try_from( self.keep )?;
		self.people.database().update( |tx| {
			for ( id , report ) in all_reports( tx )? {
				if report.closed.is_some_and( |closed| now.duration_since( closed ) > keep ) {
					delete( tx , id )?;
				}
			}
			Ok( () )
		})
	}

	fn send( &self , call: &Call , input: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let instance = read_id_of( input , "instance" )?;
		if !self.people.accounts_of( person )?.iter().any( |one| one.instance == instance ) {
			return Err( Failure::not_found( "There is no such instance." ).into() );
		}
		let message = read_text( input , "message" , LONGEST )?;
		if message.is_empty() {
			return Err( Failure::bad_input( "message" , "Say what went wrong." ).into() );
		}
		let errors = read_list( input , "errors" )?.into_iter().map( |text| {
			let ( code , request ) = text.split_once( ' ' ).unwrap_or( ( &text , "" ) );
			Seen { code: code.to_owned() , request: request.parse().ok() }
		});
		let picture = read_picture( input )?;
		let now = Timestamp::now();
		let report = Report {
			person ,
			instance ,
			at: now ,
			message ,
			app: read_id_of( input , "app" ).ok().filter( |app| self.apps.is_in( *app , instance ) ) ,
			link: read_text( input , "link" , LONGEST_LINK )? ,
			browser: read_text( input , "browser" , LONGEST_PART )? ,
			versions: read_list( input , "versions" )? ,
			errors: errors.collect() ,
			has_picture: picture.is_some() ,
			answers: Vec::new() ,
			closed: None ,
		};
		let id = Uuid::random();
		let name = self.people.name_of( person )?;
		let app = report.app.and_then( |app| self.apps.name_of( app ) ).unwrap_or_default();
		let day = SignedDuration::from_hours( 24 );
		self.people.database().update( |tx| {
			let is_new = |one: &Report| one.person == person && now.duration_since( one.at ) < day;
			if all_reports( tx )?.iter().filter( |( _ , one )| is_new( one ) ).count() >= A_DAY {
				return Err( Failure::too_many_requests( Duration::from_secs( 60 * 60 ) ).into() );
			}
			tx.put( REPORTS , &id.0 , &report )?;
			if let Some( picture ) = &picture {
				tx.put( REPORT_PICTURES , &id.0 , &URL_SAFE_NO_PAD.encode( picture ) )?;
			}
			for to in self.people.who_manages( tx , instance , Rank::InstanceAdmin )? {
				if to != person {
					let names = [ ( "name" , name.as_str() ) , ( "app" , &app ) ];
					let kind = if app.is_empty() { "told.report_host" } else { "told.report" };
					let notice = Notice::of_host( kind , &names , "/_host/reports" , now );
					leave( tx , to , &notice.tagged( format!( "report {id}" ) ) , Way::default() )?;
				}
			}
			Ok( () )
		})?;
		Ok( Json::object( [ ( "id" , id.into() ) ] ) )
	}

	/// The one with this ID, if the caller may read it.
	fn find( &self , call: &Call , tx: &Tx , id: Uuid ) -> Result<Report> {
		let gone = || Failure::not_found( "There is no such report." );
		let report: Report = tx.get( REPORTS , &id.0 )?.ok_or_else( gone )?;
		let person = call.signed_in()?.person;
		let can = self.people.who_manages( tx , report.instance , Rank::InstanceAdmin )?;
		if can.contains( &person ) { Ok( report ) } else { Err( gone().into() ) }
	}

	/// Those that the caller may read, the newest first.
	fn list( &self , call: &Call , _: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let mut all = self.people.database().view( |tx| {
			let mut all = Vec::new();
			for ( id , report ) in all_reports( tx )? {
				let can = self.people.who_manages( tx , report.instance , Rank::InstanceAdmin )?;
				if can.contains( &person ) {
					all.push( ( id , report ) );
				}
			}
			Ok( all )
		})?;
		all.sort_by_key( |( _ , one )| std::cmp::Reverse( one.at ) );
		let mut items = Vec::new();
		for ( id , one ) in all {
			let texts = |all: Vec<String>| Json::List( all.into_iter().map( Json::from ).collect() );
			let errors = one.errors.into_iter().map( |seen| {
				Json::object( [ ( "code" , seen.code.into() ) , ( "request" , seen.request.into() ) ] )
			});
			let answers = one.answers.into_iter().map( |answer| {
				Json::object( [
					( "by" , answer.by.into() ) ,
					( "at" , answer.at.into() ) ,
					( "text" , answer.text.into() ) ,
				])
			});
			let instance = self.people.instance( one.instance );
			let item = Json::object( [
				( "id" , id.into() ) ,
				( "name" , self.people.name_of( one.person )?.into() ) ,
				( "at" , one.at.into() ) ,
				( "message" , one.message.into() ) ,
				( "app" , one.app.and_then( |app| self.apps.name_of( app ) ).into() ) ,
				( "instance" , instance.map( |one| one.to_json() ).into() ) ,
				( "link" , one.link.into() ) ,
				( "browser" , one.browser.into() ) ,
				( "versions" , texts( one.versions ) ) ,
				( "errors" , Json::List( errors.collect() ) ) ,
				( "has_picture" , one.has_picture.into() ) ,
				( "answers" , Json::List( answers.collect() ) ) ,
				( "closed" , one.closed.into() ) ,
			]);
			call.hold( &item , item.texts() as u64 )?;
			items.push( item );
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	fn picture( &self , call: &Call , input: &Input ) -> Result<Json> {
		let id = read_id( input )?;
		let found: Option<String> = self.people.database().view( |tx| {
			self.find( call , tx , id )?;
			tx.get( REPORT_PICTURES , &id.0 )
		})?;
		let found = found.ok_or_else( || Failure::not_found( "It has no picture." ) )?;
		Ok( Json::object( [ ( "picture" , found.into() ) ] ) )
	}

	/// Answers one, closes it, or both. That counts for everybody who can read it.
	fn answer( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( id , text ) = ( read_id( input )? , read_text( input , "text" , LONGEST )? );
		let closes = input.flag( "closes" )?;
		if text.is_empty() && !closes {
			return Err(
				Failure::bad_input( "text" , "There is nothing to say or to close." ).into()
			);
		}
		let by = call.signed_in()?.person;
		let ( name , now ) = ( self.people.name_of( by )? , Timestamp::now() );
		let whose = self.people.database().update( |tx| {
			let mut report = self.find( call , tx , id )?;
			if report.closed.is_some() {
				return Err( Failure::not_possible( "Somebody has closed it already." ).into() );
			}
			if !text.is_empty() {
				if report.answers.len() >= MOST_ANSWERS {
					return Err( Failure::not_possible( "It has too many answers." ).into() );
				}
				report.answers.push( Answer { by: name.clone() , at: now , text: text.clone() } );
			}
			if closes {
				report.closed = Some( now );
			}
			tx.put( REPORTS , &id.0 , &report )?;
			if report.person != by {
				let kind =
					if text.is_empty() { "told.report_closed" } else { "told.report_answer" };
				let names = [ ( "name" , name.as_str() ) , ( "text" , &text ) ];
				let notice = Notice::of_host( kind , &names , "/_host/notices" , now );
				leave( tx , report.person , &notice , Way::default() )?;
			}
			Ok( report.person )
		})?;
		self.people.note( call , NOTED[ 0 ] , &self.people.name_of( whose )? )?;
		Ok( Json::Null )
	}
}
