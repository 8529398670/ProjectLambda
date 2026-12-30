//! Brings one notification to a push service, to Pushover or to iPB. curl does it, because the
//! host has no TLS of its own. It checks the certificate and follows no other address, so a name
//! that leads somewhere else ends there.

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::Stdio;

use anyhow::{ Context as _ , Result };
use jiff::{ SignedDuration , Timestamp };

use super::Urgency;
use crate::config::Sender;
use crate::curl;
use crate::encryption::{ PUSH_SIZE , PushKey , PushTo , Uuid };
use crate::json::Json;

/// How long one can take, in seconds.
const PATIENCE: &str = "20";
/// How long a signed request is good. Apple takes at most a day.
const SIGNED_FOR: SignedDuration = SignedDuration::from_hours( 1 );
/// How much of the reason for a no is kept, in characters.
const LONGEST_REASON: usize = 200;

/// The most that Pushover and iPB take, in characters.
const LONGEST_TITLE: usize = 250;
const LONGEST_TEXT: usize = 1024;

/// The push services of Apple, Google, Mozilla and Microsoft. What a browser gives is an address
/// that anyone could have written.
const HOSTS: &[ &str ] =
	&[ "web.push.apple.com" , "fcm.googleapis.com" , "updates.push.services.mozilla.com" ];
const ENDINGS: &[ &str ] = &[ ".push.apple.com" , ".push.services.mozilla.com" , ".notify.windows.com" ];

/// The host of an endpoint, if it is one of theirs.
pub( super ) fn host_of( endpoint: &str ) -> Option<&str> {
	let rest = endpoint.strip_prefix( "https://" )?;
	let ( host , path ) = rest.split_once( '/' )?;
	let is_known = HOSTS.contains( &host ) || ENDINGS.iter().any( |ending| host.ends_with( ending ) );
	let is_plain = host
		.bytes()
		.all( |byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b".-".contains( &byte ) );
	let is_whole =
		path.bytes().all( |byte| byte.is_ascii_graphic() && !b"\"\\[]{}".contains( &byte ) );
	( is_known && is_plain && is_whole && endpoint.len() <= 2048 ).then_some( host )
}

/// How that went.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Carried {
	Taken ,
	/// It can work later.
	NotNow( String ) ,
	/// It will never work.
	Refused( String ) ,
	/// There is no such browser any more.
	Gone ,
}

/// One for a browser.
#[ derive( Clone , Debug ) ]
pub struct Push<'a> {
	pub endpoint: &'a str ,
	pub public: &'a str ,
	pub auth: &'a str ,
	/// What is sealed for it.
	pub body: String ,
	/// How long the service keeps it for a device that is off.
	pub lasts: SignedDuration ,
	pub urgency: Urgency ,
	/// One that still waits there with the same is replaced.
	pub topic: Option<&'a str> ,
}

/// One for Pushover or iPB.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Message {
	pub title: String ,
	pub text: String ,
	pub link: String ,
	pub urgency: Urgency ,
}

/// Something that can bring them. Tests have one of their own.
pub trait Carry: Send + Sync {
	/// `contact` is where whoever runs the service finds the host.
	fn push( &self , push: &Push<'_> , key: &PushKey , contact: &str ) -> Carried;
	/// `user` is the key of the person at that service.
	fn message( &self , to: &Sender , user: &str , message: &Message ) -> Carried;
}

/// What a browser shows.
pub( super ) struct Shown<'a> {
	pub title: &'a str ,
	pub text: &'a str ,
	pub link: &'a str ,
	pub tag: Option<&'a str> ,
	pub unread: u64 ,
}

/// Writes it as Declarative Web Push wants it, which an iPhone shows by itself. The worker of the
/// shell reads the same in every other browser. A text that is too long is cut.
pub( super ) fn payload( shown: &Shown<'_> ) -> String {
	let write = |text: &str| {
		let unread = shown.unread.to_string();
		let notification = Json::object( [
			( "title" , shown.title.into() ) ,
			( "body" , text.into() ) ,
			( "navigate" , shown.link.into() ) ,
			( "tag" , shown.tag.unwrap_or_default().into() ) ,
			( "silent" , false.into() ) ,
			( "app_badge" , unread.as_str().into() ) ,
		]);
		// 8030 is the RFC of Web Push, and says that all of this is such a text.
		let all = [
			( "web_push" , 8030_u64.into() ) ,
			( "notification" , notification ) ,
			( "app_badge" , unread.as_str().into() ) ,
		];
		Json::object( all ).to_string()
	};
	let mut out = write( shown.text );
	let mut left = shown.text.chars().count();
	while out.len() > PUSH_SIZE && left > 0 {
		left = left * 3 / 4;
		let text: String = shown.text.chars().take( left ).collect();
		out = write( &format!( "{text}…" ) );
	}
	out
}

/// Cuts what the services would refuse.
pub( super ) fn cut( title: &str , text: &str , link: String , urgency: Urgency ) -> Message {
	let cut = |text: &str , most: usize| {
		if text.chars().count() <= most {
			return text.to_owned();
		}
		text.chars().take( most - 1 ).chain( [ '…' ] ).collect()
	};
	// They refuse one with no text.
	let text = if text.is_empty() { title } else { text };
	Message { title: cut( title , LONGEST_TITLE ) , text: cut( text , LONGEST_TEXT ) , link , urgency }
}

/// The real one.
#[ derive( Clone , Debug ) ]
pub struct Curl {
	/// A folder for what is on its way. It is sealed.
	folder: PathBuf ,
}

impl Curl {
	#[ must_use ]
	pub fn new( folder: PathBuf ) -> Self {
		// What a host left there that was stopped in the middle. The folder stays, because on a full
		// disk there could be no other.
		for left in fs::read_dir( &folder ).into_iter().flatten().flatten() {
			let _ = fs::remove_file( left.path() );
		}
		Self { folder }
	}

	fn try_push( &self , push: &Push<'_> , key: &PushKey , contact: &str ) -> Result<Carried> {
		let Some( host ) = host_of( push.endpoint ) else {
			return Ok( Carried::Refused( "it is no push service that is known".to_owned() ) );
		};
		let Ok( to ) = PushTo::read( push.public , push.auth ) else { return Ok( Carried::Gone ) };
		let signed = key.authorization(
			&format!( "https://{host}" ) ,
			contact ,
			Timestamp::now() + SIGNED_FOR ,
		);
		crate::store::private_folder( &self.folder )?;
		// The settings come through stdin, because they have the address, which is a secret.
		let file = self.folder.join( Uuid::random().to_string() );
		fs::write( &file , to.seal( push.body.as_bytes() ) )?;
		let mut settings = format!( "url = {}\n" , quoted( push.endpoint ) );
		let mut line = |name: &str , value: &str| {
			settings.push_str( &format!( "{name} = {}\n" , quoted( value ) ) );
		};
		line( "data-binary" , &format!( "@{}" , file.display() ) );
		let mut headers = vec![
			format!( "Authorization: {signed}" ) ,
			"Content-Encoding: aes128gcm".to_owned() ,
			"Content-Type: application/octet-stream".to_owned() ,
			format!( "TTL: {}" , push.lasts.as_secs().max( 0 ) ) ,
			format!( "Urgency: {}" , push.urgency.as_str() ) ,
			"Expect:".to_owned() ,
		];
		headers.extend( push.topic.map( |topic| format!( "Topic: {topic}" ) ) );
		for header in headers {
			line( "header" , &header );
		}
		let answer = run( &settings );
		let _ = fs::remove_file( &file );
		let ( status , reason ) = answer?;
		Ok( read_push( status , &reason ) )
	}
}

/// What the answer of a push service means.
fn read_push( status: u16 , reason: &str ) -> Carried {
	match status {
		200..=299 => Carried::Taken ,
		404 | 410 => Carried::Gone ,
		// Apple says so if it does not know the browser.
		400 if reason.contains( "BadWebPushToken" ) => Carried::Gone ,
		_ => read( status , reason ) ,
	}
}

fn read( status: u16 , reason: &str ) -> Carried {
	let reason: String =
		reason.chars().filter( |sign| !sign.is_control() ).take( LONGEST_REASON ).collect();
	match status {
		200..=299 => Carried::Taken ,
		0 => Carried::NotNow( "it cannot be reached".to_owned() ) ,
		408 | 425 | 429 | 500.. => Carried::NotNow( format!( "it answered with {status}" ) ) ,
		_ => Carried::Refused( format!( "it answered with {status} {reason}" ) ) ,
	}
}

impl Carry for Curl {
	fn push( &self , push: &Push<'_> , key: &PushKey , contact: &str ) -> Carried {
		self.try_push( push , key , contact )
			.unwrap_or_else( |error| Carried::NotNow( format!( "{error:#}" ) ) )
	}

	fn message( &self , to: &Sender , user: &str , message: &Message ) -> Carried {
		let priority = match message.urgency {
			Urgency::Low => "-1" ,
			Urgency::Normal => "0" ,
			Urgency::High => "1" ,
		};
		let mut settings = zeroize::Zeroizing::new( format!( "url = {}\n" , quoted( &to.address ) ) );
		for ( name , value ) in [
			( "token" , to.token.reveal() ) ,
			( "user" , user ) ,
			( "title" , &message.title ) ,
			( "message" , &message.text ) ,
			( "url" , &message.link ) ,
			( "priority" , priority ) ,
		] {
			settings.push_str( &format!(
				"data-urlencode = {}\n" ,
				quoted( &format!( "{name}={value}" ) )
			));
		}
		match run( &settings ) {
			Ok( ( status , _ ) ) => read( status , "" ) ,
			Err( error ) => Carried::NotNow( format!( "{error:#}" ) ) ,
		}
	}
}

/// Lets curl do it, and gives the status, or 0 if there was no answer, and what came with it.
fn run( settings: &str ) -> Result<( u16 , String )> {
	let mut child = curl::command( PATIENCE )
		.args( [ "--config" , "-" ] )
		.args( [ "--proto" , "=https,http" , "--write-out" , "%{http_code}" ] )
		.stdin( Stdio::piped() )
		.stdout( Stdio::piped() )
		.stderr( Stdio::null() )
		.spawn()
		.context( "curl" )?;
	let mut input = child.stdin.take().context( "the input of curl" )?;
	input.write_all( settings.as_bytes() )?;
	drop( input );
	let ( _ , mut answer ) = curl::finish( child , curl::MOST )?;
	let status = answer.split_off( answer.len().saturating_sub( 3 ) );
	let status = String::from_utf8_lossy( &status ).parse().unwrap_or( 0 );
	Ok( ( status , String::from_utf8_lossy( &answer ).into_owned() ) )
}

/// A text for curl's own settings.
pub( crate ) fn quoted( text: &str ) -> String {
	let mut out = String::from( "\"" );
	for sign in text.chars() {
		match sign {
			'"' | '\\' => out.extend( [ '\\' , sign ] ) ,
			'\n' => out.push_str( "\\n" ) ,
			sign if sign.is_control() => {}
			sign => out.push( sign ) ,
		}
	}
	out.push( '"' );
	out
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn only_the_known_push_services() {
		for good in [
			"https://web.push.apple.com/abc" ,
			"https://fcm.googleapis.com/fcm/send/abc:DEF-_1" ,
			"https://updates.push.services.mozilla.com/wpush/v2/a" ,
			"https://wns2-by3p.notify.windows.com/w/?token=a%2b" ,
		] {
			assert!( host_of( good ).is_some() , "{good}" );
		}
		for bad in [
			"http://web.push.apple.com/abc" ,
			"https://web.push.apple.com" ,
			"https://example.com/web.push.apple.com/" ,
			"https://example.com@web.push.apple.com/a" ,
			"https://web.push.apple.com:8443/a" ,
			"https://web.push.apple.com.example.com/a" ,
			"https://.notify.windows.com\\@a.notify.windows.com/a" ,
			"https://127.0.0.1/a" ,
			"https://web.push.apple.com/a\"\nurl = b" ,
			"file:///etc/passwd" ,
			"https://web.push.apple.com/[1-1000000000]" ,
			"https://web.push.apple.com/{a,b}" ,
		] {
			assert!( host_of( bad ).is_none() , "{bad}" );
		}
	}

	#[ test ]
	fn what_an_answer_means() {
		assert_eq!( read_push( 201 , "" ) , Carried::Taken );
		assert_eq!( read_push( 404 , "" ) , Carried::Gone );
		assert_eq!( read_push( 410 , "" ) , Carried::Gone );
		assert_eq!( read_push( 400 , r#"{"reason":"BadWebPushToken"}"# ) , Carried::Gone );
		assert!(
			matches!( read_push( 400 , "BadJwtToken" ) , Carried::Refused( text ) if text.contains( "BadJwt" ) )
		);
		for status in [ 0 , 429 , 500 , 503 ] {
			assert!( matches!( read_push( status , "" ) , Carried::NotNow( _ ) ) , "{status}" );
		}
	}

	#[ test ]
	fn long_texts_are_cut() {
		for text in
			[ "a".repeat( 100_000 ) , "\u{1}".repeat( 5000 ) , "ä".repeat( 3000 ) , "short".to_owned() ]
		{
			let shown = Shown {
				title: "Todo: Card due" ,
				text: &text ,
				link: "https://a/_host/notices/1" ,
				tag: None ,
				unread: 3 ,
			};
			let made = payload( &shown );
			assert!( made.len() <= PUSH_SIZE );
			assert_eq!( made.contains( '…' ) , text != "short" );
			assert!( made.contains( r#""app_badge":"3""# ) && Json::parse( made.as_bytes() ).is_ok() );
		}
		let message = cut( &"t".repeat( 300 ) , &"x".repeat( 2000 ) , String::new() , Urgency::Low );
		assert_eq!( ( message.title.chars().count() , message.text.chars().count() ) , ( 250 , 1024 ) );
		assert_eq!( cut( "Only a title" , "" , String::new() , Urgency::Low ).text , "Only a title" );
	}
}
