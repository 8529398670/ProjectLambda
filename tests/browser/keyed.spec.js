// Lambdas that open the docs which a page names, and hosts that make more of it.
import { loseAnswers } from "./calls.js";
import { another , callsOf , expect , frameOf , signIn , test } from "./fixtures.js";

async function openTest( page , address = "" ) {
	await page.goto( `${address}/test` );
	return frameOf( page );
}

let made = 0;
const newId = () => `keyed-${process.pid}-${Date.now()}-${++made}`;

const create = ( frame , id , data ) => frame.evaluate( ( [ id , data ] ) => host.docs.create( "cards" , data , { id } ) , [ id , data ] );
const get = ( frame , id ) => frame.evaluate( ( id ) => host.docs.get( "cards" , id ).then( ( doc ) => doc.data , ( error ) => error.code ) , id );

// run lets the lambda send requests, and gives the result or the code of each. If the call
// itself fails, it gives that code.
const run = ( frame , docs , requests ) => frame.evaluate( async ( [ docs , requests ] ) => {
	const sent = requests.map( ( [ verb , input ] ) => ( { verb , input: { collection: "cards" , ...input } } ) );
	try {
		const { answers } = await host.call( "lambdas/docs" , { requests: sent } , { docs } );
		return answers.map( ( { result , error } ) => result ?? error.code );
	} catch ( error ) {
		return error.code;
	}
} , [ docs , requests ] );

test( "a lambda opens and changes what the page names" , async ( { owner , browser , host } ) => {
	const ids = [ newId() , newId() , newId() ];
	const [ first , second , third ] = ids;
	const frame = await openTest( owner );
	for ( const [ n , id ] of ids.entries() ) await create( frame , id , { n , of: first , title: `Milk ${n}` } );

	const some = { collection: "cards" , ids: [ first , second ] };
	let answers = await run( frame , [ { ...some , change: true } ] , [
		[ "docs.get" , { id: first } ],
		[ "docs.get" , { id: third } ],
		[ "docs.set" , { id: first , fields: { n: 10 } } ],
		[ "docs.add_to_number" , { id: first , field: "n" , by: 1 } ],
		[ "docs.delete" , { id: second } ],
		[ "docs.create" , { data: {} } ],
	] );
	expect( answers[ 0 ].data ).toEqual( { n: 0 , of: first , title: "Milk 0" } );
	expect( answers[ 1 ] ).toBe( "no_key" );
	expect( [ answers[ 2 ].revision , answers[ 3 ].value , answers[ 4 ].revision , answers[ 5 ] ] ).toEqual( [ 2 , 11 , 2 , "not_allowed" ] );
	expect( await get( frame , first ) ).toEqual( { n: 11 , of: first , title: "Milk 0" } );
	expect( await get( frame , second ) ).toBe( "not_found" );

	// Only to read, and only what fits.
	const where = { field: "n" , op: "at_least" , value: 11 };
	const mine = { and: [ { field: "of" , op: "is" , value: first } , where ] };
	answers = await run( frame , [ { collection: "cards" , where: mine } ] , [
		[ "docs.query" , { where: { field: "of" , op: "is" , value: first } } ],
		[ "docs.set" , { id: first , fields: {} } ],
	] );
	expect( answers[ 0 ].items.map( ( { id } ) => id ) ).toEqual( [ first ] );
	expect( answers[ 0 ].closed ).toBeGreaterThan( 0 );
	expect( answers[ 1 ] ).toBe( "not_allowed" );

	// A new doc opens here, on another device, and after the next change.
	const fresh = newId();
	answers = await run( frame , [ { collection: "cards" , ids: [] , create: true } ] , [
		[ "docs.create" , { id: fresh , data: { title: "Made" , n: 1 } } ],
		[ "docs.set" , { id: fresh , fields: { n: 2 } } ],
	] );
	expect( answers[ 1 ].revision ).toBe( 2 );
	expect( await get( frame , fresh ) ).toEqual( { title: "Made" , n: 2 } );
	await another( browser , async ( page ) => {
		await signIn( page , await host.link() );
		const other = await openTest( page , host.address );
		await other.evaluate( () => host.docs.list( "cards" ) );
		expect( await get( other , fresh ) ).toEqual( { title: "Made" , n: 2 } );
		expect( await get( other , first ) ).toEqual( { n: 11 , of: first , title: "Milk 0" } );
		await other.evaluate( ( id ) => host.docs.set( "cards" , id , { n: 3 } ) , fresh );
	} );
	expect( await get( frame , fresh ) ).toEqual( { title: "Made" , n: 3 } );
	// The host forgot the key, and the next change of a device gives the doc another one.
	const keyOf = () => owner.evaluate( ( id ) => {
		const copy = Docs.copy( Page.current , Page.current.collections.find( ( { name } ) => name === "cards" ) );
		return Crypt.base64( copy.keyOf( copy.find( id ).item ) );
	} , first );
	const before = await keyOf();
	await frame.evaluate( ( id ) => host.docs.set( "cards" , id , { n: 12 } ) , first );
	expect( await keyOf() ).not.toBe( before );
} );

test( "a number with many digits gets through a lambda" , async ( { owner } ) => {
	const id = newId();
	const frame = await openTest( owner );
	const text = await owner.evaluate( async ( id ) => {
		const page = Page.current;
		const collection = page.collections.find( ( { name } ) => name === "cards" );
		await Docs.run( page , { verb: "docs.create" , input: Fields.read( `{"collection":"cards","id":"${id}","data":{"big":12345678901234567890.123}}` ) } );
		const requests = [ { verb: "docs.set" , input: { collection: "cards" , id , fields: { a: 2 } } } ];
		await Docs.answer( page , { verb: "lambdas.call" , input: { lambda: "lambdas/docs" , input: { requests } , docs: [ { collection: "cards" , ids: [ id ] , change: true } ] } } );
		await Docs.fetch( page , collection , [ id ] );
		const copy = Docs.copy( page , collection );
		return JSON.stringify( copy.dataOf( copy.find( id ) ) );
	} , id );
	expect( text ).toContain( "12345678901234567890.123" );
	expect( await get( frame , id ) ).toMatchObject( { a: 2 } );
} );

test( "what a page can name" , async ( { owner } ) => {
	const frame = await openTest( owner );
	const calls = await callsOf( owner );
	const cards = { collection: "cards" };
	for ( const [ docs , want ] of [
		[ {} , "bad_input" ],
		[ [ "cards" ] , "bad_input" ],
		[ [ { ...cards , change: 1 } ] , "bad_input" ],
		[ [ { ...cards , ids: [ "a/b" ] } ] , "bad_input" ],
		[ [ { ...cards , ids: [] , where: { field: "n" , op: "exists" } } ] , "bad_input" ],
		[ [ { ...cards , where: { field: "n" , op: "near" } } ] , "bad_input" ],
		[ [ { collection: "notes" } ] , "not_listed" ],
		[ [ { collection: "reports" , change: true } ] , "not_allowed" ],
	] ) expect( await run( frame , docs , [] ) , JSON.stringify( docs ) ).toBe( want );
	const echo = await frame.evaluate( () => host.call( "lambdas/echo" , {} , { docs: [ { collection: "cards" } ] } ).catch( ( error ) => error.code ) );
	expect( echo ).toBe( "not_listed" );
	expect( calls.filter( ( { verb } ) => verb === "lambdas.call" ) ).toEqual( [] );
	expect( await run( frame , [ { collection: "reports" } ] , [] ) ).toEqual( [] );
} );

// lie changes what the host says about a doc from now on.
const lie = ( page , id , kind , more = {} ) => page.evaluate( ( [ id , kind , more ] ) => {
	const send = Page.send;
	const turn = ( text ) => ( text[ 0 ] === "A" ? "B" : "A" ) + text.slice( 1 );
	Page.send = async function ( page , request ) {
		const envelope = await send.call( this , page , request );
		const { items , permits } = envelope.result ?? {};
		const item = items?.find( ( one ) => one.id === id );
		if ( ![ "docs.get" , "docs.changes" ].includes( request.verb ) || !item ) return envelope;
		const { sealed } = item;
		const permit = permits?.[ sealed.permit ];
		if ( kind === "none" ) delete sealed.permit;
		if ( kind === "missing" ) delete permits[ sealed.permit ];
		if ( kind === "signature" ) permit.signature = turn( permit.signature );
		if ( kind === "text" ) permit.text = permit.text.replace( `"create":false` , `"create":true` );
		if ( kind === "action" ) sealed.action = Transport.newId();
		if ( kind === "body" ) sealed.body = turn( sealed.body );
		if ( kind === "other" ) {
			sealed.permit = more.name;
			envelope.result.permits = { ...permits , [ more.name ]: more.permit };
		}
		return envelope;
	};
} , [ id , kind , more ] );

test( "a change of a lambda that nobody allowed is noticed" , async ( { owner } ) => {
	const [ id , other ] = [ newId() , newId() ];
	let frame = await openTest( owner );
	for ( const one of [ id , other ] ) await create( frame , one , { n: 1 } );
	const change = ( one ) => run( frame , [ { collection: "cards" , ids: [ one ] , change: true } ] , [ [ "docs.set" , { id: one , fields: { n: 2 } } ] ] );
	await change( other );
	// A good permit, but for another doc.
	const more = await owner.evaluate( async ( id ) => {
		const { result } = await Page.send( Page.current , { verb: "docs.get" , input: { collection: "cards" , ids: [ id ] } } );
		const name = result.items[ 0 ].sealed.permit;
		return { name , permit: result.permits[ name ] };
	} , other );
	await change( id );
	for ( const kind of [ "none" , "missing" , "signature" , "text" , "action" , "body" , "other" ] ) {
		frame = await openTest( owner );
		await owner.evaluate( () => Docs.forget() );
		await lie( owner , id , kind , more );
		expect( await get( frame , id ) , kind ).toBe( "bad_doc" );
	}
	frame = await openTest( owner );
	expect( await get( frame , id ) ).toEqual( { n: 2 } );
} );

test( "a permit ends with the next change of a device" , async ( { owner } ) => {
	const id = newId();
	let frame = await openTest( owner );
	await create( frame , id , { n: 1 } );
	const set = ( n ) => [ [ "docs.set" , { id , fields: { n } } ] ];
	const docs = [ { collection: "cards" , ids: [ id ] , change: true } ];
	// More than one change in a call, and a second call, are fine.
	await run( frame , docs , [ ...set( 2 ) , ...set( 3 ) ] );
	await run( frame , docs , set( 4 ) );
	expect( await get( frame , id ) ).toEqual( { n: 4 } );
	const old = await owner.evaluate( async ( id ) => ( await Page.send( Page.current , { verb: "docs.get" , input: { collection: "cards" , ids: [ id ] } } ) ).result , id );
	await frame.evaluate( ( id ) => host.docs.set( "cards" , id , { n: 5 } ) , id );
	expect( await get( frame , id ) ).toEqual( { n: 5 } );

	// The host has the lambda's key, and signs one more change with it.
	const isTaken = await owner.evaluate( async ( { items , permits } ) => {
		const copy = Docs.copy( Page.current , Page.current.collections.find( ( { name } ) => name === "cards" ) );
		const { publicKey , key } = await Crypt.signer( Crypt.random( 32 ) );
		const { readPermit } = copy;
		copy.readPermit = async function ( ...given ) { return { ...await readPermit.apply( this , given ) , sign: publicKey }; };
		const made = async ( revision ) => {
			const item = structuredClone( { ...items[ 0 ] , revision } );
			const [ wrapped , body ] = [ item.sealed.key , item.sealed.body ].map( ( text ) => Crypt.fromBase64( text ) );
			item.sealed.signature = Crypt.base64( await Crypt.sign( key , "doc.change" , copy.fields( item , item.sealed , wrapped , body ) ) );
			return item;
		};
		const know = copy.docs.get( items[ 0 ].uuid );
		const take = async ( item ) => copy.take( { items: [ item ] , permits } , ++Copy.clock , false ).then( () => "taken" , ( { code } ) => code );
		const after = await take( await made( know.item.revision + 1 ) );
		// Without the device's change it is one like any other.
		copy.docs.delete( items[ 0 ].uuid );
		return [ after , await take( await made( know.item.revision + 1 ) ) ];
	} , old );
	expect( isTaken ).toEqual( [ "bad_doc" , "taken" ] );
} );

test( "a permit is good for one call" , async ( { owner } ) => {
	const id = newId();
	const frame = await openTest( owner );
	await create( frame , id , { n: 1 } );
	const codes = await owner.evaluate( async ( id ) => {
		const page = Page.current;
		let sent;
		const send = Page.send;
		Page.send = function ( page , request ) {
			if ( request.verb === "lambdas.call" ) sent = request;
			return send.call( this , page , request );
		};
		const input = { requests: [ { verb: "docs.get" , input: { collection: "cards" , id } } ] };
		const first = await Docs.answer( page , { verb: "lambdas.call" , input: { lambda: "lambdas/docs" , input , docs: [ { collection: "cards" , ids: [ id ] } ] } } );
		const again = async ( request ) => ( await send.call( Page , page , request ) ).error?.code;
		return [
			first.result.answers[ 0 ].result.data.n,
			await again( { ...sent , action_id: Transport.newId() } ),
			await again( { ...sent , input: { ...sent.input , lambda: "lambdas/play" } } ),
		];
	} , id );
	expect( codes ).toEqual( [ 1 , "not_allowed" , "not_allowed" ] );
} );

test( "a call whose answer is lost goes again, and its lambda runs once" , async ( { owner , host } ) => {
	const id = newId();
	const frame = await openTest( owner );
	await create( frame , id , { n: 0 } );
	const add = [ [ "docs.add_to_number" , { id , field: "n" , by: 1 } ] ];
	// Some messages come before the call, so each one is lost in turn.
	for ( let after = 0; after < 4; after++ ) {
		loseAnswers( host , 1 , after );
		const [ answer ] = await run( frame , [ { collection: "cards" , ids: [ id ] , change: true } ] , add );
		host.tunnel.meddle = null;
		expect( answer.value , `message ${after}` ).toBe( after + 1 );
	}
	expect( await get( frame , id ) ).toEqual( { n: 4 } );
} );
