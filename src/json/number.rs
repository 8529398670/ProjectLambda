//! Numbers as they are written, and adding them as JavaScript does.

use std::cmp::Ordering;

/// The largest power of ten that is worked out, on either side.
const MOST_POWER: i64 = 1_000_000_000_000_000;

/// Writes a number so that two of the same value become the same text. `text` has to
/// be a number of JSON.
///
/// One with a power of ten beyond `MOST_POWER` stays as it is.
pub( super ) fn plain( text: &str ) -> String {
	let ( minus , rest ) = text.strip_prefix( '-' ).map_or( ( "" , text ) , |rest| ( "-" , rest ) );
	let ( digits , power ) = rest.split_once( [ 'e' , 'E' ] ).unwrap_or( ( rest , "0" ) );
	let ( whole , part ) = digits.split_once( '.' ).unwrap_or( ( digits , "" ) );
	let joined = format!( "{whole}{part}" );
	let digits = joined.trim_start_matches( '0' );
	let short = digits.trim_end_matches( '0' );
	if short.is_empty() {
		return "0".to_owned();
	}
	match power.parse::<i64>() {
		Ok( power ) if ( -MOST_POWER + 1..MOST_POWER ).contains( &power ) => {
			let moved = ( digits.len() - short.len() ) as i64 - part.len() as i64;
			format!( "{minus}{short}e{}" , power + moved )
		}
		_ => text.to_owned() ,
	}
}

/// Compares two numbers by their value, however long they are. Two are equal here only if
/// `plain` writes them alike.
#[ must_use ]
pub fn compare( one: &str , other: &str ) -> Ordering {
	let ( ( sign , size , digits ) , ( other_sign , other_size , other_digits ) ) =
		( measure( one ) , measure( other ) );
	let mut order = ( size , digits ).cmp( &( other_size , other_digits ) );
	if sign < 0 {
		order = order.reverse();
	}
	sign.cmp( &other_sign ).then( order ).then_with( || plain( one ).cmp( &plain( other ) ) )
}

/// Gives the sign of a number, how many digits it has before the point, and its digits
/// without the zeros around them. A power of ten beyond `MOST_POWER` counts as that one.
fn measure( text: &str ) -> ( i8 , i64 , String ) {
	let ( sign , rest ) = text.strip_prefix( '-' ).map_or( ( 1 , text ) , |rest| ( -1 , rest ) );
	let ( digits , power ) = rest.split_once( [ 'e' , 'E' ] ).unwrap_or( ( rest , "0" ) );
	let ( whole , part ) = digits.split_once( '.' ).unwrap_or( ( digits , "" ) );
	let joined = format!( "{whole}{part}" );
	let digits = joined.trim_start_matches( '0' );
	if digits.is_empty() {
		return ( 0 , 0 , String::new() );
	}
	// One that does not fit is as good as the largest.
	let beyond = if power.starts_with( '-' ) { -MOST_POWER } else { MOST_POWER };
	let power = power.parse().unwrap_or( beyond ).clamp( -MOST_POWER , MOST_POWER );
	let size = power + digits.len() as i64 - part.len() as i64;
	( sign , size , digits.trim_end_matches( '0' ).to_owned() )
}

/// Reads a number as JavaScript does, which can change its last digits. There is none if
/// it is too large.
#[ must_use ]
pub fn to_float( text: &str ) -> Option<f64> {
	text.parse::<f64>().ok().filter( |number| number.is_finite() )
}

/// Reads a number that JavaScript would write with the same value again. It would
/// change any other.
fn hold( text: &str ) -> Option<f64> {
	let number = to_float( text )?;
	( plain( &write( number ) ) == plain( text ) ).then_some( number )
}

/// Whether JavaScript can work with a number without changing it.
#[ must_use ]
pub fn is_held( text: &str ) -> bool {
	hold( text ).is_some()
}

/// Adds two numbers in 64 bits. Without a sum, one of them is not held, or the sum is
/// too large.
#[ must_use ]
pub fn add( one: &str , other: &str ) -> Option<String> {
	let sum = hold( one )? + hold( other )?;
	sum.is_finite().then( || write( sum ) )
}

/// Gives the opposite of a number that is held. Any other stays as it is.
#[ must_use ]
pub fn negate( text: &str ) -> String {
	hold( text ).map_or_else( || text.to_owned() , |number| write( -number ) )
}

/// Writes a finite number as JavaScript does.
#[ must_use ]
pub fn write( number: f64 ) -> String {
	if number == 0.0 {
		return "0".to_owned();
	}
	// This has the fewest digits that are read as the same number again.
	let shortest = format!( "{:e}" , number.abs() );
	// Two such texts can be as close to the number. JavaScript takes the even one, and so
	// does writing with a fixed count of digits.
	let count =
		shortest.bytes().take_while( |&byte| byte != b'e' ).filter( u8::is_ascii_digit ).count();
	let even = format!( "{:.*e}" , count - 1 , number.abs() );
	let written = if even.parse() == Ok( number.abs() ) { even } else { shortest };
	let ( digits , power ) = written.split_once( 'e' ).expect( "it is written with an e" );
	let digits = digits.replace( '.' , "" );
	let power: i32 = power.parse().expect( "it is written with a power" );
	let minus = if number < 0.0 { "-" } else { "" };
	let zeros = |count: i32| "0".repeat( usize::try_from( count ).unwrap_or( 0 ) );
	let count = i32::try_from( digits.len() ).expect( "there are 17 digits at most" );
	match power {
		0..=20 if count <= power + 1 => format!( "{minus}{digits}{}" , zeros( power + 1 - count ) ) ,
		0..=20 => {
			let ( whole , part ) = digits.split_at( usize::try_from( power ).unwrap_or( 0 ) + 1 );
			format!( "{minus}{whole}.{part}" )
		}
		-6..=-1 => format!( "{minus}0.{}{digits}" , zeros( -power - 1 ) ) ,
		_ => {
			let ( first , rest ) = digits.split_at( 1 );
			let point = if rest.is_empty() { "" } else { "." };
			format!( "{minus}{first}{point}{rest}e{power:+}" )
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	/// The texts are what JavaScript gives.
	#[ test ]
	fn written_as_in_javascript() {
		for ( number , text ) in [
			( 0.0 , "0" ) ,
			( -0.0 , "0" ) ,
			( 7.0 , "7" ) ,
			( -120.0 , "-120" ) ,
			( 12.5 , "12.5" ) ,
			( 0.1 + 0.2 , "0.30000000000000004" ) ,
			( 1e20 , "100000000000000000000" ) ,
			( 123_456_789_012_345_680_000.0 , "123456789012345680000" ) ,
			( 1e21 , "1e+21" ) ,
			( -1.5e300 , "-1.5e+300" ) ,
			( 0.000_001 , "0.000001" ) ,
			( 0.000_001_25 , "0.00000125" ) ,
			( 1e-7 , "1e-7" ) ,
			( 5e-324 , "5e-324" ) ,
			( f64::MAX , "1.7976931348623157e+308" ) ,
			( 9_007_199_254_740_992.0 , "9007199254740992" ) ,
			( 1_152_921_504_606_846_976.0 , "1152921504606847000" ) ,
			( -4_218_736_171_515_753.0 / 4.0 , "-1054684042878938.2" ) ,
			( 4_218_736_171_515_755.0 / 4.0 , "1054684042878938.8" ) ,
		] {
			assert_eq!( write( number ) , text );
			assert!( is_held( text ) , "{text}" );
		}
	}

	#[ test ]
	fn one_text_for_each_value() {
		for ( text , want ) in [
			( "0" , "0" ) ,
			( "-0.00e99999999999999999999" , "0" ) ,
			( "1" , "1e0" ) ,
			( "1.0" , "1e0" ) ,
			( "10E-1" , "1e0" ) ,
			( "0.1e+0001" , "1e0" ) ,
			( "-1200" , "-12e2" ) ,
			( "0.0120" , "12e-3" ) ,
			( "12345678901234567890.10" , "123456789012345678901e-1" ) ,
			( "1e999999999999999" , "1e999999999999999" ) ,
			( "1.0e1000000000000000" , "1.0e1000000000000000" ) ,
			( "1.0e-99999999999999999999" , "1.0e-99999999999999999999" ) ,
		] {
			assert_eq!( plain( text ) , want , "{text}" );
		}
	}

	/// Each is smaller than the next.
	#[ test ]
	fn in_order() {
		let sorted = [
			"-1e99999999999999999999" ,
			"-1e400" ,
			"-12.5" ,
			"-12" ,
			"-0.1" ,
			"-1e-400" ,
			"0" ,
			"1e-99999999999999999999" ,
			"1e-400" ,
			"0.09" ,
			"0.1" ,
			"1" ,
			"9" ,
			"10" ,
			"100.5" ,
			"9007199254740992" ,
			"9007199254740993" ,
			"1e400" ,
			"1e99999999999999999999" ,
		];
		for ( at , one ) in sorted.iter().enumerate() {
			for ( other_at , other ) in sorted.iter().enumerate() {
				assert_eq!( compare( one , other ) , at.cmp( &other_at ) , "{one} {other}" );
			}
		}
		for ( one , other ) in [ ( "0" , "-0.0" ) , ( "1" , "1.0" ) , ( "100" , "1e2" ) , ( "-0.5" , "-5E-1" ) ] {
			assert_eq!( compare( one , other ) , Ordering::Equal , "{one} {other}" );
		}
	}

	#[ test ]
	fn numbers_that_would_change() {
		for text in [
			"9007199254740993" ,
			"12345678901234567890" ,
			"1152921504606846976" ,
			"0.10000000000000000000001" ,
			"1e400" ,
			"-1e400" ,
			"1e-400" ,
		] {
			assert!( !is_held( text ) , "{text}" );
			assert_eq!( add( text , "0" ) , None );
		}
		assert_eq!( add( "1.7976931348623157e+308" , "1e308" ) , None );
	}
}
