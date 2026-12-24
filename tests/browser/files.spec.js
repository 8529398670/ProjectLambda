// Files of docs that only the owner's devices open, and hosts that do not tell the truth about
// them.
import { another , breakCalls , expect , mendCalls , signIn , test } from "./fixtures.js";
import { code , get , list , openTest , put , testFiles , withDoc } from "./files.js";
import { TestHost } from "./host.js";

testFiles( { isReadable: false } );

test( "names and inputs that are no good" , async ( { owner } ) => {
	const { frame , id } = await withDoc( owner );
	const file = await put( frame , id , "a" );
	for ( const name of [ "" , " " , ".." , "a/b" , "a\\b" , "a\nb" , "a\u202Egpj.exe" , "x".repeat( 256 ) ] ) {
		expect( await code( put( frame , id , "a" , { name } ) ) , name ).toBe( "bad_input" );
		expect( await frame.evaluate( ( [ id , name ] ) => host.files.rename( id , name ).catch( ( { code } ) => code ) , [ file.id , name ] ) ).toBe( "bad_input" );
	}
	const codes = await frame.evaluate( async ( [ doc , id ] ) => {
		const inputs = [
			[ "files.put" , { collection: "cards" , doc , file: "text" } ] , [ "files.put" , { collection: "reports" , doc , file: new Blob() } ],
			[ "files.put" , { collection: "cards" , doc: "none" , file: new Blob() } ] , [ "files.put" , { collection: "cards" , doc , file: new Blob() , copies: { huge: new Blob() } } ],
			[ "files.get" , { file: id , size: "huge" } ] , [ "files.get" , { file: "abc" } ] , [ "files.get" , {} ] , [ "files.list" , { collection: "notes" , doc } ],
			[ "files.start" , {} ] , [ "files.send" , {} ] , [ "files.read" , { file: id , piece: 0 } ],
		];
		return Promise.all( inputs.map( ( [ verb , input ] ) => host.send( verb , input ).then( () => "fine" , ( { code } ) => code ) ) );
	} , [ id , file.id ] );
	expect( codes ).toEqual( [ "bad_input" , "not_allowed" , "not_found" , "bad_input" , "bad_input" , "bad_input" , "bad_input" , "not_listed" , "not_allowed" , "not_allowed" , "not_allowed" ] );
	expect( await list( frame , id ) ).toHaveLength( 1 );
} );

// lie changes what the host says about files from now on.
const lie = ( page , kind , more = {} ) => page.evaluate( ( [ kind , more ] ) => {
	window.trueSend ??= Page.send;
	const last = {};
	Page.send = async function ( page , request , beside ) {
		const { verb , input } = request;
		const asked = { ...request , input: { ...input } };
		if ( verb === "files.read" && kind === "swapped" ) asked.input.piece = 1 - input.piece;
		if ( verb === "files.read" && kind === "other" ) asked.input.file = more.id;
		const envelope = await window.trueSend.call( this , page , asked , beside );
		if ( verb === "files.read" ) {
			if ( kind === "byte" ) envelope.beside[ 100 ] ^= 1;
			if ( kind === "missing" ) envelope.beside = new Uint8Array();
			if ( kind === "repeated" ) envelope.beside = last.piece ??= envelope.beside;
		}
		const items = verb === "files.details" ? [ envelope.result ] : verb === "files.list" ? envelope.result?.items : [];
		for ( const item of items ?? [] ) {
			if ( kind === "size" ) item.size -= 1;
			if ( kind === "piece" ) item.piece *= 2;
			if ( kind === "info" ) item.info = more.info;
			if ( kind === "key" ) Object.assign( item , { key: more.key , info: more.info } );
			if ( kind === "copy" ) item.copies = { small: more };
			if ( kind === "whole" ) Object.assign( item , more );
		}
		return envelope;
	};
} , [ kind , more ] );

const known = ( page , file ) => page.evaluate( async ( file ) => ( await Page.send( Page.current , { verb: "files.details" , input: { file } } ) ).result , file );

test( "a host that does not tell the truth about files is noticed" , async ( { owner } ) => {
	let { frame , id } = await withDoc( owner );
	const text = { times: 900_000 };
	const file = await put( frame , id , "0123456789" , text );
	const second = await put( frame , id , "abcdefghij" , text );
	const other = await known( owner , second.id );
	for ( const [ kind , more ] of [
		[ "byte" , {} ] , [ "missing" , {} ] , [ "swapped" , {} ] , [ "repeated" , {} ] , [ "size" , {} ] , [ "piece" , {} ],
		[ "other" , other ] , [ "info" , other ] , [ "key" , other ] , [ "whole" , other ],
	] ) {
		frame = await openTest( owner );
		await lie( owner , kind , more );
		expect( await code( get( frame , file.id ) ) , kind ).toBe( "bad_file" );
	}
	// One file as the small copy of another.
	frame = await openTest( owner );
	await lie( owner , "copy" , other );
	expect( await code( get( frame , file.id , { size: "small" } ) ) ).toBe( "bad_file" );
	expect( ( await get( frame , file.id ) ).end ).toBe( "56789" );

	// A file that the host made up itself. In the list nothing names the files, so the doc's own
	// key has to lead there.
	const forged = await owner.evaluate( () => {
		const key = Crypt.random( 32 );
		const id = Crypt.fileId( key );
		const info = Files.sealInfo( key , id , { name: "Lie" , type: "text/plain" , size: 0 } );
		return { id , size: 0 , info , file_key: Crypt.base64( key ) , copies: {} };
	} );
	frame = await openTest( owner );
	await lie( owner , "whole" , forged );
	expect( await code( list( frame , id ) ) ).toBe( "bad_file" );
	expect( await code( get( frame , file.id ) ) ).toBe( "bad_file" );
} );

test( "the host cannot take the key for the files away, or give another one" , async ( { owner } ) => {
	const { frame , id } = await withDoc( owner );
	await put( frame , id , "One" );
	for ( const [ kind , want ] of [ [ "none" , "bad_doc" ] , [ "wrong" , "bad_doc" ] ] ) {
		const got = await owner.evaluate( async ( [ kind , id ] ) => {
			const send = Page.send;
			Page.send = async function ( page , request , beside ) {
				const envelope = await send.call( this , page , request , beside );
				for ( const { sealed } of envelope.result?.items ?? [] ) {
					if ( !sealed ) continue;
					if ( kind === "none" ) delete sealed.files_key; else sealed.files_key = `B${sealed.files_key.slice( 1 )}`;
				}
				return envelope;
			};
			try { return ( await Docs.answer( Page.current , { verb: "docs.get" , input: { collection: "cards" , id } } ) ).error?.code; } finally { Page.send = send; }
		} , [ kind , id ] );
		expect( got , kind ).toBe( want );
	}
} );

test( "what carries the traffic cannot change a piece" , async ( { owner , host } ) => {
	const { frame , id } = await withDoc( owner );
	const file = await put( frame , id , "Whole" );
	let left = 2;
	host.tunnel.meddle = async ( { path , body } , forward ) => {
		if ( path !== "/_host/sealed-bytes" || left === 0 ) return forward();
		left--;
		const changed = Buffer.from( body );
		if ( left === 1 ) {
			changed[ changed.length - 1 ] ^= 1;
			return forward( changed );
		}
		const answer = await forward();
		answer.body[ answer.body.length - 1 ] ^= 1;
		return answer;
	};
	// It breaks on the way there, and goes again.
	const next = await put( frame , id , "Next" );
	expect( left ).toBe( 0 );
	left = 1;
	expect( ( await get( frame , next.id ) ).text ).toBe( "Next" );
	expect( left ).toBe( 0 );
	host.tunnel.meddle = null;
	expect( ( await get( frame , file.id ) ).text ).toBe( "Whole" );
} );

test( "an upload goes on when the host was started again" , async ( { browser } ) => {
	const host = await TestHost.start();
	try {
		await another( browser , async ( page ) => {
			await signIn( page , await host.link() );
			const frame = await openTest( page , host.address );
			await frame.evaluate( () => host.docs.create( "cards" , {} , { id: "a" } ) );
			await breakCalls( page , "^files\\.(send|finish)$" );
			const sending = put( frame , "a" , "0123456789" , { times: 1_000_000 } );
			await page.waitForTimeout( 500 );
			await host.halt();
			await host.launch();
			await mendCalls( page );
			expect( await get( frame , ( await sending ).id ) ).toMatchObject( { length: 10_000_000 } );
		} );
	} finally {
		await host.stop();
	}
} );
