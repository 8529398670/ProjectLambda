// The shell's rules for the overall pick, against tests/alike/picks.json.
import { readFile } from "node:fs/promises";
import path from "node:path";
import { expect , frameOf , isOpen , test } from "./fixtures.js";

const cases = await readFile( path.join( import.meta.dirname , "../alike/picks.json" ) , "utf8" );

// tryAll runs in the page and gives a line for each case that comes out differently.
function tryAll( text ) {
	const { read , follows , counts } = JSON.parse( text );
	const wrong = [];
	const check = ( about , got , wanted ) => { if ( got !== wanted ) wrong.push( `${about}: want ${wanted}, got ${got}` ); };
	const write = ( more , before ) => {
		const pick = { number: 1 , previous: null , key_number: 1 , host: { level: "balanced" } , instances: [] , people: [] , ...more };
		if ( pick.number > 1 && before !== undefined && !Object.hasOwn( more , "previous" ) ) pick.previous = Crypt.hashText( before );
		return JSON.stringify( pick );
	};
	for ( const { about , pick , want } of read ) check( about , Pick.read( write( pick , "before" ) ).wrong ?? "good" , want );
	for ( const { about , before , pick , want } of follows ) {
		const old = before && write( before , "before" );
		const isNext = Pick.follows( Pick.read( write( pick , old ) ).pick , old && Pick.read( old ).pick , old && Crypt.hashText( old ) );
		check( about , isNext ? "good" : "order" , want );
	}
	for ( const { about , pick , instance , person , want } of counts ) {
		check( about , Object.values( Pick.counts( Pick.read( write( pick ) ).pick , instance , person ) ).join( " " ) , want );
	}
	return wrong;
}

test( "what is picked, and what counts for whom" , async ( { owner } ) => {
	await owner.goto( "/" );
	await isOpen( owner );
	expect( await owner.evaluate( tryAll , cases ) ).toEqual( [] );
});

// tricked gives what a browser believes after each answer of a host that does not tell the truth.
async function tricked() {
	const { me , instance } = Page.current;
	// The page of an app does not need this by itself.
	await Owner.open();
	const { key_number } = Owner.version.list;
	const says = ( host_access ) => ( { host: { level: "balanced" , host_access } , instances: [] , people: [] } );
	const next = async ( all , picked , secret = Owner.secret ) => {
		const last = all.at( -1 );
		const before = last && { pick: Pick.read( last.text ).pick , hash: Crypt.hashText( last.text ) };
		return [ ...all , await Picks.write( picked , before , key_number , secret ) ];
	};
	const [ first , other ] = [ await next( [] , says( "all" ) ) , await next( [] , says( "none" ) ) ];
	const second = await next( first , says( "none" ) );
	const third = await next( second , says( "all" ) );
	const forged = await next( third , says( "chosen" ) , new Uint8Array( 32 ) );
	const believed = async ( versions ) => {
		await Picks.take( me.id , versions && { versions , owner_texts: [] } );
		return `${Picks.all.length} ${Picks.counts( instance.id , me.id ).host_access}`;
	};
	const found = {};
	found.nothing = await believed( null );
	found.first = await believed( first );
	found.otherFirst = await believed( other );
	found.second = await believed( second );
	found.older = await believed( first );
	found.hidden = await believed( null );
	found.third = await believed( third );
	found.forged = await believed( forged );
	found.gap = await believed( [ third[ 0 ] , third[ 2 ] ] );
	found.hiddenAll = await believed( null );
	// It is still so in a tab that has only what the browser keeps.
	Picks.forget();
	found.hiddenLater = await believed( null );
	found.back = await believed( third );
	return found;
}

test( "a browser goes on with the newest pick that the owner signed" , async ( { owner } ) => {
	await owner.goto( "/test" );
	await frameOf( owner );
	expect( await owner.evaluate( tricked ) ).toEqual( {
		nothing: "0 chosen",
		first: "1 all",
		otherFirst: "1 chosen",
		second: "2 none",
		older: "2 none",
		hidden: "2 none",
		third: "3 all",
		forged: "3 chosen",
		gap: "3 chosen",
		hiddenAll: "3 chosen",
		hiddenLater: "3 chosen",
		back: "3 all",
	});
});
