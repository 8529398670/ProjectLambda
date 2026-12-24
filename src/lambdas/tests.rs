use std::time::Duration;

use super::answer::read;
use crate::runner::{ End , Limits , Outcome };

const LIMITS: Limits = Limits { output: 100 , time: Duration::ZERO , stop: None };

fn outcome( end: End , stdout: &str ) -> Outcome {
	let took = Duration::from_millis( 1234 );
	Outcome { end , stdout: stdout.into() , took , memory: None }
}

/// The result, or the status, the code and whether the log gets a reason.
fn answer( end: End , stdout: &str ) -> Result<String , ( u16 , String , bool )> {
	let read = read( &outcome( end , stdout ) , &LIMITS , false );
	read.map( |( result , _ )| result.to_string() ).map_err( |wrong| {
		let is_lost = wrong.failure.code == "sandbox_ended";
		assert_eq!( wrong.failure.source , if is_lost { "host" } else { "lambda" } );
		( wrong.failure.status , wrong.failure.code.into_owned() , wrong.reason.is_some() )
	} )
}

fn exited( code: i32 , stdout: &str ) -> Result<String , ( u16 , String , bool )> {
	answer( End::Exited( Some( code ) ) , stdout )
}

#[ test ]
fn results() {
	for ( stdout , want ) in [
		( r#"{"result": {"moved": 7}}"# , r#"{"moved":7}"# ) ,
		( r#"{"result": null}"# , "null" ) ,
		( "\n {\"result\": [1.50], \"more\": 1} \n\n" , "[1.50]" ) ,
	] {
		assert_eq!( exited( 0 , stdout ).unwrap() , want );
		let failed = Err( ( 500 , "lambda_failed".to_owned() , true ) );
		assert_eq!( exited( 1 , stdout ) , failed );
		assert_eq!( answer( End::Exited( None ) , stdout ) , failed );
	}
}

/// Small objects take a hundred times more memory than their text.
#[ test ]
fn a_result_of_many_values() {
	let many = |count: usize| format!( r#"{{"result":[{}0]}}"# , "0,".repeat( count ) );
	assert!( exited( 0 , &many( 90_000 ) ).is_ok() );
	let bad = exited( 0 , &many( 100_000 ) ).unwrap_err();
	assert_eq!( ( bad.1.as_str() , bad.2 ) , ( "bad_lambda_answer" , true ) );
	// An error is sent too, so its memory counts as well.
	let details = "{},".repeat( 1000 );
	let error =
		format!( r#"{{"error":{{"code":"a","message":"b","details":{{"list":[{details}0]}}}}}}"# );
	let wrong = read( &outcome( End::Exited( Some( 1 ) ) , &error ) , &LIMITS , false ).unwrap_err();
	assert_eq!( wrong.failure.code , "a" );
	assert!( wrong.held.is_some() );
}

#[ test ]
fn bad_answers() {
	for stdout in [
		"" ,
		" \n" ,
		"moved 7" ,
		"7" ,
		"[]" ,
		"{}" ,
		r#"{"result": 1} {"result": 2}"# ,
		r#"{"result": 1, "result": 2}"# ,
		r#"{"result": 1, "error": {"code": "a", "message": "b"}}"# ,
		r#"{"result": 1, "error": null}"# ,
		r#"{"error": "busy"}"# ,
		r#"{"error": {"message": "b"}}"# ,
		r#"{"error": {"code": "a"}}"# ,
		r#"{"error": {"code": "a", "message": " "}}"# ,
		r#"{"error": {"code": "", "message": "b"}}"# ,
		r#"{"error": {"code": "Not busy", "message": "b"}}"# ,
		r#"{"error": {"code": "a\nb", "message": "b"}}"# ,
		r#"{"error": {"code": "a", "message": "b", "status": "409"}}"# ,
		r#"{"error": {"code": "a", "message": "b", "details": []}}"# ,
	] {
		assert_eq!(
			exited( 0 , stdout ) ,
			Err( ( 500 , "bad_lambda_answer".to_owned() , true ) ) ,
			"{stdout}"
		);
		assert_eq!( exited( 1 , stdout ) , Err( ( 500 , "lambda_failed".to_owned() , true ) ) , "{stdout}" );
	}
}

#[ test ]
fn errors_of_a_lambda() {
	for ( status , want ) in [
		( "" , 500 ) ,
		( r#", "status": null"# , 500 ) ,
		( r#", "status": 409"# , 409 ) ,
		( r#", "status": 599"# , 599 ) ,
		( r#", "status": 200"# , 500 ) ,
		( r#", "status": 600"# , 500 ) ,
		( r#", "status": 409.5"# , 500 ) ,
		( r#", "status": -409"# , 500 ) ,
		( r#", "status": 502"# , 500 ) ,
		( r#", "status": 503"# , 503 ) ,
		( r#", "status": 504"# , 500 ) ,
	] {
		let stdout = format!( r#"{{"error": {{"code": "busy", "message": "Later."{status}}}}}"# );
		for code in [ 0 , 1 ] {
			assert_eq!( exited( code , &stdout ) , Err( ( want , "busy".to_owned() , false ) ) , "{status}" );
		}
	}
	let stdout = r#"{"error": {"code": "busy", "message": "Later.", "details": {"tries": 3}}}"#;
	let failure =
		read( &outcome( End::Exited( Some( 0 ) ) , stdout ) , &LIMITS , false ).unwrap_err().failure;
	assert_eq!( ( &*failure.message , failure.details[ "tries" ].to_string() ) , ( "Later." , "3".into() ) );
}

#[ test ]
fn stopped_and_not_started() {
	let result = r#"{"result": 1}"#;
	for ( end , status , code ) in [
		( End::TimedOut , 500 , "timed_out" ) ,
		( End::TooMuchOutput( 101 ) , 413 , "too_big" ) ,
		( End::NotStarted( "no".to_owned() ) , 500 , "lambda_failed" ) ,
		( End::OutOfMemory , 500 , "out_of_memory" ) ,
		( End::Gone , 500 , "sandbox_ended" ) ,
	] {
		assert_eq!( answer( end , result ) , Err( ( status , code.to_owned() , true ) ) );
	}
}

/// Its answer is the line. One that ends has not finished it.
#[ test ]
fn a_warm_lambda() {
	let ask = |end , stdout| {
		let read = read( &outcome( end , stdout ) , &LIMITS , true );
		read.map( |( result , _ )| result.to_string() ).map_err( |wrong| wrong.failure.code )
	};
	let ( line , error ) = ( "{\"result\": 1}\n" , r#"{"error": {"code": "busy", "message": "b"}}"# );
	assert_eq!( ask( End::Answered , line ).unwrap() , "1" );
	assert_eq!( ask( End::Answered , error ).unwrap_err() , "busy" );
	assert_eq!( ask( End::Exited( Some( 0 ) ) , line.trim() ).unwrap_err() , "lambda_failed" );
	assert_eq!( ask( End::Exited( Some( 1 ) ) , error ).unwrap_err() , "busy" );
}
