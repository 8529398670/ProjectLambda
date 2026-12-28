use std::time::{ Duration , Instant };

use super::memory::{ Memory , State , Whose };
use super::numbers::Numbers;
use crate::encryption::{ BoxKey , ConnectionKeys , Key , Uuid };

const HOUR: Duration = Duration::from_secs( 60 * 60 );
const SECOND: Duration = Duration::from_secs( 1 );

fn keys() -> ConnectionKeys {
	let public = BoxKey::random().public();
	ConnectionKeys::new( &public , b"" , b"" , &Key::random() , &Key::random() )
}

/// Adds a connection that is open and has taken number 1.
fn add_open( memory: &Memory , keys: &ConnectionKeys , whose: Whose , now: Instant ) -> Uuid {
	let id = Uuid::random();
	memory.add( id , keys.clone() , now );
	assert!( memory.take( id , 1 , State::New , now ) );
	memory.open( id , whose );
	id
}

#[ test ]
fn each_number_once_in_any_order() {
	let mut numbers = Numbers::default();
	assert!( numbers.is_empty() && !numbers.take( 0 ) );
	// 1 to 1,009 in an order that jumps around, because 1,009 is a prime.
	let mixed: Vec<u64> = ( 1..1009 ).map( |step| step * 367 % 1009 ).collect();
	for number in &mixed {
		assert!( !numbers.is_used( *number ) && numbers.take( *number ) , "{number}" );
	}
	for number in &mixed {
		assert!( numbers.is_used( *number ) && !numbers.take( *number ) , "{number}" );
	}
}

#[ test ]
fn how_far_a_number_can_be_overtaken() {
	let mut numbers = Numbers::default();
	assert!( numbers.take( 10 ) && numbers.take( 1034 ) );
	// 1,024 before the highest is the last one that is remembered.
	assert!( !numbers.take( 10 ) && !numbers.take( 9 ) && numbers.take( 11 ) );
	assert!( numbers.take( 1035 ) && !numbers.take( 11 ) );
	assert!( numbers.take( 12 ) && !numbers.take( 1034 ) );
	// Marks from before a big jump do not count for the numbers after it.
	for far in [ 1035 + 1024 , 1035 + 5000 , u64::MAX ] {
		assert!( numbers.take( far ) && !numbers.take( far ) );
		for near in [ far - 1 , far - 500 , far - 1023 ] {
			assert!( numbers.take( near ) && !numbers.take( near ) , "{near}" );
		}
		assert!( !numbers.take( far - 1025 ) );
	}
}

#[ test ]
fn a_message_is_taken_only_as_it_was_found() {
	let ( memory , now ) = ( Memory::new( Instant::now() ) , Instant::now() );
	let id = Uuid::random();
	memory.add( id , keys() , now );
	assert_eq!( memory.find( id , now ).unwrap().1 , State::New );
	assert!( memory.take( id , 1 , State::New , now ) );
	// Two that both came first: only one of them opens it.
	assert!( !memory.take( id , 2 , State::New , now ) );
	let opening = memory.find( id , now ).unwrap().1;
	assert!( opening == State::Opening && !memory.take( id , 2 , opening , now ) );
	memory.open( id , Whose::Nobody );
	let open = State::Open( Whose::Nobody );
	assert!( memory.take( id , 2 , open , now ) && !memory.take( id , 2 , open , now ) );
	assert!( !memory.take( id , 3 , State::Open( Whose::Session( id ) ) , now ) );

	// Once the shell has asked about it, a late message is not taken any more.
	assert_eq!( memory.close( id , &[ 1 , 2 , 3 , 4 ] ) , Some( vec![ 1 , 2 ] ) );
	assert!( !memory.take( id , 3 , open , now ) );
	memory.open( id , Whose::Nobody );
	assert_eq!( memory.find( id , now ).unwrap().1 , State::Closed );
	assert_eq!( memory.close( id , &[ 3 , 2 ] ) , Some( vec![ 2 ] ) );
	assert_eq!( memory.close( Uuid::random() , &[ 1 ] ) , None );
}

#[ test ]
fn an_hour_without_use_ends_one() {
	let start = Instant::now();
	let memory = Memory::new( start );
	let id = add_open( &memory , &keys() , Whose::Nobody , start );
	let later = start + HOUR.checked_sub( SECOND ).unwrap();
	assert!( memory.take( id , 2 , State::Open( Whose::Nobody ) , later ) );
	assert!( memory.find( id , start + HOUR ).is_some() );
	assert!( memory.find( id , later + HOUR ).is_none() );
	assert!( !memory.take( id , 3 , State::Open( Whose::Nobody ) , later + HOUR ) );
	assert_eq!( memory.remembers( start + HOUR ) , HOUR );
}

#[ test ]
fn too_many_push_out_the_oldest_that_is_signed_out() {
	let start = Instant::now();
	let ( memory , keys ) = ( Memory::new( start ) , keys() );
	let owner = add_open( &memory , &keys , Whose::Session( Uuid::random() ) , start );
	let first = add_open( &memory , &keys , Whose::Nobody , start + SECOND );
	let second = add_open( &memory , &keys , Whose::Nobody , start + 2 * SECOND );
	let now = start + 3 * SECOND;
	for _ in 3..10_000 {
		memory.add( Uuid::random() , keys.clone() , now );
	}
	let is_there = |id| memory.find( id , now ).is_some();
	assert!( is_there( owner ) && is_there( first ) );
	assert_eq!( memory.remembers( now ) , 3 * SECOND );
	memory.add( Uuid::random() , keys.clone() , now );
	assert!( is_there( owner ) && !is_there( first ) && is_there( second ) );
	// What it took is forgotten, so a shell may only trust what is newer than that.
	assert_eq!( memory.remembers( now ) , 2 * SECOND );
	for _ in 0..3 {
		memory.add( Uuid::random() , keys.clone() , now );
	}
	assert!( is_there( owner ) && !is_there( second ) );
	// The others had taken nothing.
	assert_eq!( memory.remembers( now ) , SECOND );
}
