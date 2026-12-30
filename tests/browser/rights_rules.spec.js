// The shell's rules for what an account signs for its API keys, against tests/alike/rights.json.
import { readFile } from "node:fs/promises";
import path from "node:path";
import { expect , isOpen , test } from "./fixtures.js";

const cases = await readFile( path.join( import.meta.dirname , "../alike/rights.json" ) , "utf8" );

// tryAll runs in the page and gives a line for each case that comes out differently.
async function tryAll( text ) {
	const { read , lists , follows , may } = JSON.parse( text );
	const [ account , id ] = [ "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa" , "11111111-1111-4111-8111-111111111111" ];
	const sign = Crypt.base64( ( await Crypt.signer( Crypt.random( 32 ) ) ).publicKey );
	const box = Crypt.base64( Crypt.boxPair( Crypt.random( 32 ) ).publicKey );
	const wrong = [];
	const check = ( about , got , wanted ) => { if ( got !== wanted ) wrong.push( `${about}: want ${wanted}, got ${got}` ); };
	const fill = ( value , field , many = 0 , one = "" ) => {
		for ( let at = 0; at < many; at++ ) value[ field ][ `${at.toString( 16 ).padStart( 8 , "0" )}-0000-4000-8000-000000000000` ] = one;
		return JSON.stringify( value );
	};
	const right = ( more , many ) => fill( { id , kind: "key" , account , sign , box , collections: {} , ...more } , "collections" , many , "read" );
	const list = ( more , before , many ) => fill( { account , number: 1 , previous: more.number > 1 ? Crypt.hashText( before ) : null , rights: {} , ...more } , "rights" , many , "AAAA" );
	for ( const { about , right: more , without = [] , many , want } of read ) {
		const text = Object.entries( JSON.parse( right( more , many ) ) ).filter( ( [ name ] ) => !without.includes( name ) );
		check( about , Right.read( JSON.stringify( Object.fromEntries( text ) ) ).wrong ?? "good" , want );
	}
	for ( const { about , right: more , many , want } of lists ) check( about , Right.readList( list( more , "before" , many ) ).wrong ?? "good" , want );
	for ( const { about , before , list: more , want } of follows ) {
		const old = before && list( before , "before" );
		const isNext = Right.follows( Right.readList( list( more , old ?? "before" ) ).list , old && Right.readList( old ).list , old );
		check( about , isNext ? "good" : "order" , want );
	}
	for ( const { about , collections , collection , want } of may ) check( about , Right.may( { collections } , collection ) ?? "nothing" , want );
	return wrong;
}

test( "what an account signs for its API keys" , async ( { owner } ) => {
	await owner.goto( "/" );
	await isOpen( owner );
	expect( await owner.evaluate( tryAll , cases ) ).toEqual( [] );
});
