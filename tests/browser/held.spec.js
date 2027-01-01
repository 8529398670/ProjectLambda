// An account that somebody had, then somebody else, and then the first one again: a browser finds whose
// key signed what, and believes the host nothing about it.
import { expect , test } from "./fixtures.js";

const look = ( page , change = "" ) => page.evaluate( async ( change ) => {
	const sign = async ( secret , label , fields ) => Crypt.base64( await Crypt.sign( ( await Owner.signer( secret ) ).key , label , fields ) );
	const [ account , one , two ] = [ 1 , 2 , 3 ].map( () => Transport.newId() );
	// person makes somebody with keys of these numbers.
	const person = async ( id , numbers ) => {
		const made = { id , secrets: new Map() , texts: [] };
		let [ previous , signer ] = [ null , null ];
		for ( const number of numbers ) {
			const secret = Crypt.random( 32 );
			const text = JSON.stringify( { person: id , number , previous , sign: Crypt.base64( ( await Owner.signer( secret ) ).publicKey ) } );
			made.texts.push( { text , signature: await sign( signer ?? secret , "person.public" , [ text ] ) } );
			made.secrets.set( number , secret );
			( [ previous , signer ] = [ Crypt.hashText( text ) , secret ] );
		}
		made.first = Crypt.hashText( made.texts[ 0 ].text );
		return made;
	};
	const owner = Crypt.random( 32 );
	const owner_texts = [ await OwnerKey.make( owner , 1 ) ];
	const root = { hash: Crypt.hashText( owner_texts[ 0 ].text ) };
	const first = await person( one , [ 1 , 2 , 7 ] );
	// The other one has keys with the same numbers, and goes on with their own after they gave it back.
	const other = await person( two , [ 1 , 2 , 3 , 5 , 6 , 7 ] );
	const keys = [];
	const own = new Map();
	const key = async ( number , by ) => {
		const made = Crypt.random( 32 );
		const box = Crypt.boxPair( Crypt.subkey( made , "account.box" ) ).publicKey;
		const { publicKey , key: signer } = await Crypt.signer( Crypt.subkey( made , "account.sign" ) );
		const text = JSON.stringify( { account , number , box: Crypt.base64( box ) , sign: Crypt.base64( publicKey ) } );
		keys.push( { text , signature: await sign( by.secrets.get( number ) , "account.public" , [ text ] ) } );
		own.set( number , signer );
	};
	for ( const number of [ 1 , 2 ] ) await key( number , first );
	for ( const number of [ 5 , 6 ] ) await key( number , other );
	const went = async ( to , number , previous , key_number , pair ) => {
		const text = JSON.stringify( { kind: "person" , from: one , to , number , previous , keys: pair } );
		const signature = Crypt.base64( await Crypt.sign( own.get( key_number ) , "merged.into" , [ text ] ) );
		return { text , signatures: [ { key_number: 1 , signature: await sign( owner , "merged.into" , [ text ] ) } , { account , key_number , signature } ] };
	};
	const go = await went( two , 1 , null , 2 , { from: first.first , to: other.first } );
	const back = await went( one , 2 , Crypt.hashText( go.text ) , 6 , { from: first.first , to: first.first } );
	const people = [ first , other ].map( ( { id , texts } ) => ( { person: id , texts } ) );
	const item = { account , person: one , keys , texts: first.texts.slice( 0 , 2 ) , known: [] , went: { texts: [] , owner_texts , before: [ go , back ] , people: [ { person: one , texts: first.texts.slice( 0 , 2 ) } , people[ 1 ] ] } };
	const renew = async () => {
		await key( 7 , first );
		( [ item.texts , item.went.people[ 0 ].texts ] = [ first.texts , first.texts ] );
	};
	if ( change === "renewed" ) await renew();
	if ( change === "given" ) Object.assign( item , { person: two , texts: other.texts.slice( 0 , 5 ) } , { went: { ...item.went , before: [ go ] , people: [ people[ 0 ] , { person: two , texts: other.texts.slice( 0 , 5 ) } ] } } );
	// The other one goes on making keys for what they gave back.
	if ( change === "too late" ) await key( 7 , other );
	if ( change === "left out" ) item.went.before = [ go ];
	if ( change === "nothing said" ) item.went.before = [];
	if ( change === "made up" ) {
		const fake = await person( two , [ 1 , 2 , 3 , 5 , 6 ] );
		item.went.people[ 1 ].texts = fake.texts;
	}
	const found = await Trust.check( account , item , root );
	return { state: found.state , newest: found.newest , numbers: [ ...found.keys.keys() ].sort() , people: found.givers?.size };
} , change );

test( "whoever has an account for a while signs its keys only for that time" , async ( { owner } ) => {
	expect( await look( owner ) ).toEqual( { state: "new" , newest: 6 , numbers: [ 1 , 2 , 5 , 6 ] , people: 2 } );
	expect( await look( owner , "renewed" ) ).toEqual( { state: "new" , newest: 7 , numbers: [ 1 , 2 , 5 , 6 , 7 ] , people: 2 } );
	expect( await look( owner , "given" ) ).toEqual( { state: "new" , newest: 6 , numbers: [ 1 , 2 , 5 , 6 ] , people: 2 } );
	for ( const lie of [ "left out" , "made up" ] ) expect( ( await look( owner , lie ) ).state , lie ).toBe( "changed" );
	// Nothing counts that the one who has it now did not sign, or that somebody signed after their time.
	expect( await look( owner , "too late" ) ).toEqual( { state: "new" , newest: 6 , numbers: [ 1 , 2 , 5 , 6 ] , people: 2 } );
	expect( ( await look( owner , "nothing said" ) ).numbers ).toEqual( [ 1 , 2 ] );
});
