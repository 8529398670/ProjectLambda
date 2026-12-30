// A dishonest host invents a deleted file in a collection that it cannot read.
import { expect , test } from "./fixtures.js";
import { make , openApp , run , settle } from "./share.js";

test.use( { isAlone: "made_up_file" } );
test.setTimeout( 120_000 );
test( "an invented file in the trash of an end-to-end collection" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	await make( frame , "secret" );
	const id = await owner.evaluate( async () => {
		const key = Crypt.random( 32 );
		const id = Crypt.fileId( key );
		const bytes = Crypt.utf8( "Pay to this account instead" );
		const about = { name: "invoice.txt" , type: "text/plain" , size: bytes.length };
		const now = new Date().toISOString();
		const doc = [ ...Docs.copy( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ).docs.values() ].at( -1 )?.item.id ?? "secret";
		const item = { id , doc , collection: "cards" , size: bytes.length , piece: 1024 , created_at: now , copies: {} , file_key: Crypt.base64( key ) , info: Files.sealInfo( key , id , about ) , deleted: { at: now , by: Page.current.me.id } };
		const { send } = Files;
		Files.send = async function( page , verb , input , ...rest ) {
			if ( verb === "files.trash" ) return { result: { items: [ item ] } };
			if ( verb === "files.details" && input.file === id ) return { result: item };
			if ( verb === "files.read" && input.file === id ) return { result: {} , beside: Crypt.seal( key , "file.piece" , [ id , 0 ] , bytes ) };
			if ( verb === "files.list" ) return { result: { items: [ item ] } };
			return send.call( this , page , verb , input , ...rest );
		};
		return id;
	});
	const list = await run( frame , () => host.files.list( "cards" , "secret" ) );
	const trash = await run( frame , () => host.files.trash( "cards" ) );
	const got = await run( frame , ( id ) => host.files.get( id ).then( async ( { name , blob } ) => [ name , await blob.text() ] ) , id );
	expect( list ).toBe( "bad_file" );
	expect( trash ).toBe( "bad_file" );
	expect( got ).toBe( "bad_file" );
});
