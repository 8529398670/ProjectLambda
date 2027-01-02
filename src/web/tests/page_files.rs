use serde_json::json;

use super::client::{ Answer , get , send };
use super::sign_in::{ Browser , with_app };
use super::{ HOME , Host };

/// The start of the address of a page's files, up to and with the last /.
fn files_of( host: &Host , browser: &Browser , path: &str ) -> String {
	let opened = browser.send( host , HOME , "session.open_page" , &json!( { "path": path } ) );
	opened.envelope()[ "result" ][ "files" ].as_str().unwrap().to_owned()
}

fn is_missing( answer: &Answer ) -> bool {
	( answer.status , answer.text() ) == ( 404 , "Not Found" )
}

#[ test ]
fn a_page_loads_its_own_files() {
	let host = with_app();
	let owner = Browser::signed_in( &host );
	let files = files_of( &host , &owner , "/test" );
	for ( name , kind ) in [
		( "index.html" , "text/html; charset=utf-8" ) ,
		( "js/app.js" , "text/javascript; charset=utf-8" ) ,
		( "style.css" , "text/css; charset=utf-8" ) ,
		( "%69ndex.html" , "text/html; charset=utf-8" ) ,
		( "index.html?a=1" , "text/html; charset=utf-8" ) ,
	] {
		// Without a cookie, because a locked page sends none.
		let answer = get( &host , &format!( "{files}{name}" ) , &[] );
		assert_eq!( ( answer.status , answer.header( "Content-Type" ) ) , ( 200 , kind ) , "{name}" );
		assert!( answer.header( "Content-Security-Policy" ).contains( &format!( "{HOME}{files} " ) ) );
		let known = [ ( "If-None-Match" , answer.header( "ETag" ) ) ];
		assert_eq!( get( &host , &format!( "{files}{name}" ) , &known ).status , 304 , "{name}" );
	}
	assert_eq!( send( &host , "POST" , &format!( "{files}index.html" ) , &[] , b"" ).status , 405 );

	for name in [
		"" ,
		"none.js" ,
		"js" ,
		"js/" ,
		"config.yaml" ,
		"Config.yaml" ,
		"config%2Eyaml" ,
		"js/../config.yaml" ,
		"../reports/index.html" ,
		"..%2Freports%2Findex.html" ,
		"%2e%2e/reports/index.html" ,
		"%2E%2E%2freports/index.html" ,
		".%2e/reports/index.html" ,
		"..\\reports\\index.html" ,
		"..%5Creports%5Cindex.html" ,
		"%252e%252e/reports/index.html" ,
		"js/../../reports/index.html" ,
		"./index.html" ,
		"/index.html" ,
		"//index.html" ,
		"/etc/passwd" ,
		"index.html/" ,
		"index.html%00" ,
		"index.html%" ,
		"index.html%2" ,
		"index.html%zz" ,
		"%ff" ,
		"%+1ndex.html" ,
		".hidden" ,
	] {
		assert!( is_missing( &get( &host , &format!( "{files}{name}" ) , &[] ) ) , "{name}" );
	}
	// The sites that the page lists are in the policy of each file, for all but scripts.
	for headers in [ &[][ .. ] , &[ ( "If-None-Match" , "x" ) ] ] {
		let answer = get( &host , &format!( "{files}index.html" ) , headers );
		assert_eq!( answer.status , 200 );
		let policy = answer.header( "Content-Security-Policy" );
		for part in policy.split( "; " ) {
			let is_open = [ "style-src" , "img-src" , "media-src" , "font-src" , "connect-src" ]
				.contains( &part.split( ' ' ).next().unwrap() );
			assert_eq!( part.contains( " https://pictures.example.com" ) , is_open , "{part}" );
		}
		assert!( policy.contains( " wss://pictures.example.com;" ) , "{policy}" );
	}

	// Reports has a page of its own, so its files have another address.
	let reports = files_of( &host , &owner , "/test/reports" );
	assert_ne!( reports , files );
	let answer = get( &host , &format!( "{reports}index.html" ) , &[] );
	assert_eq!( answer.status , 200 );
	let policy = answer.header( "Content-Security-Policy" );
	assert!( !policy.contains( "example.com;" ) && !policy.contains( "wasm" ) );
	assert!( is_missing( &get( &host , &format!( "{reports}js/app.js" ) , &[] ) ) );
}

#[ test ]
fn only_a_good_secret_opens_files() {
	let host = with_app();
	let owner = Browser::signed_in( &host );
	let files = files_of( &host , &owner , "/test" );
	let ( start , secret ) = files.trim_end_matches( '/' ).rsplit_once( '/' ).unwrap();
	assert_eq!( secret.len() , 107 );
	let status = |secret: &str| get( &host , &format!( "{start}/{secret}/index.html" ) , &[] ).status;
	assert_eq!( status( secret ) , 200 );
	// Each part of it counts: the session, the page and the proof.
	for at in [ 0 , 10 , 21 , 22 , 30 , 42 , 43 , 60 , 85 ] {
		let other = if &secret[ at..=at ] == "A" { "B" } else { "A" };
		assert_eq!(
			status( &format!( "{}{other}{}" , &secret[ ..at ] , &secret[ at + 1.. ] ) ) ,
			404 ,
			"{at}"
		);
	}
	for bad in [ &secret[ ..85 ] , &format!( "{secret}A" ) , "a" , &"A".repeat( 86 ) ] {
		assert_eq!( status( bad ) , 404 , "{bad}" );
	}

	// A session of its own on another device goes on.
	let phone = Browser::signed_in( &host );
	let on_phone = files_of( &host , &phone , "/test" );
	assert_ne!( on_phone , files );
	assert_eq!( owner.send( &host , HOME , "session.sign_out" , &json!( {} ) ).code() , "" );
	assert_eq!( status( secret ) , 404 );
	assert_eq!( get( &host , &format!( "{on_phone}index.html" ) , &[] ).status , 200 );
}
