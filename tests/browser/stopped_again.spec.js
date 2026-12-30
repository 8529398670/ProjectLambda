// A key is stopped in this browser. The host keeps that from another browser of the same person, which goes
// on signing lists with the key on them. What it signs comes back to this browser.
import { expect , test } from "./fixtures.js";
import { make , openApp } from "./share.js";
test.use( { isAlone: "stopped_again" } );
test.setTimeout( 200_000 );
const ask = async ( host , key , verb , input ) => ( await ( await fetch( `${host.address}/_host/api` , { method: "POST" , headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` } , body: JSON.stringify( { verb , input } ) } ) ).json() );

for ( const isFork of [ false , true ] ) test( `a change by a stopped key, with a list of another browser: ${isFork}` , async ( { owner , host } ) => {
	const id = `diary-${isFork}`;
	const start = await openApp( owner , host );
	await make( start , id );
	await owner.goto( `${host.address}/_host/keys` );
	const body = owner.locator( "#manage-body" );
	const button = body.getByRole( "button" , { name: "Make a key" , exact: true } );
	await button.click();
	await body.getByLabel( "Name" , { exact: true } ).fill( `Thief ${isFork}` );
	await button.click();
	const field = body.getByLabel( "Key" , { exact: true } );
	await field.waitFor();
	const key = await field.inputValue();
	await openApp( owner , host );
	await owner.evaluate( async ( id ) => {
		const collection = Docs.collection( Page.current , { collection: "cards" } );
		await Docs.sync( Page.current , collection );
		window.asked = [];
		Ask.show = async ( heading , text ) => { window.asked.push( text ); return false; };
		window.before = ( await Docs.ask( Page.current , "rights.read" , {} ) ).list;
		window.isHiding = true;
		const { ask } = Docs;
		Docs.ask = async function( page , verb , input , ...rest ) {
			if ( window.isHiding && verb === "rights.save" ) return {};
			const answer = structuredClone( await ask.call( this , page , verb , input , ...rest ) );
			if ( window.isHiding && Array.isArray( answer.items ) ) answer.items = answer.items.filter( ( one ) => one.id !== id );
			if ( window.isHiding && verb === "rights.read" ) Object.assign( answer , { docs: [] , ended: [] } );
			if ( window.fork ) {
				if ( answer.rights_lists ) answer.rights_lists[ page.me.id ] = window.fork;
				if ( verb === "rights.read" ) answer.list = window.fork;
			}
			return answer;
		};
	} , id );
	const wrote = await ask( host , key , "docs.set" , { collection: "cards" , id , fields: { title: "written by the thief" } } );
	const found = await owner.evaluate( async ( [ id , right , isFork ] ) => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Transport.send( "api_keys.stop" , { id: right } );
		const isOut = await Granting.stopped( [ page.me.id ] , right );
		const mine = Granting.lists.get( page.me.id );
		const knows = { isOut , isStopped: ( await Firsts.stopped( page.me.id ) ).has( right ) , isOnList: right in JSON.parse( mine.text ).rights };
		const copy = Docs.copy( page , collection );
		const titleNow = () => copy.dataOf( copy.find( id ) ).title;
		const before = titleNow();
		if ( isFork ) {
			// The other browser has the keys of the account too, and signed two lists since then, such as for
			// another key. It never heard that this one was stopped.
			const { signer } = copy.keys.all.get( copy.keys.newest );
			const old = JSON.parse( window.before.text );
			const text = JSON.stringify( { ...old , number: JSON.parse( mine.text ).number + 1 , previous: Crypt.hashText( window.before.text ) } );
			window.fork = { text , key_number: copy.keys.newest , signature: Crypt.base64( await Crypt.sign( signer , "account.rights" , [ text ] ) ) };
		}
		window.isHiding = false;
		copy.position = "";
		copy.syncedAt = 0;
		let code = "";
		try { await Docs.sync( page , collection ); } catch ( error ) { code = error.code ?? String( error ); }
		const shown = titleNow();
		const byKey = copy.find( id ).item.sealed.right === right;
		const errors = [];
		await Granting.keepUp( page , {} ).catch( ( error ) => errors.push( error.code ?? String( error ) ) );
		const after = copy.find( id ).item;
		return { knows , before , code , shown , byKey , errors , after: { title: titleNow() , signedByAccount: !after.sealed.right , revision: after.revision } , asked: window.asked };
	} , [ id , key.split( "." )[ 1 ] , isFork ] );
	expect( found.shown ).toBe( id );
});
