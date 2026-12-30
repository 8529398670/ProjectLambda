// What somebody can still sign who may not change a doc any more: a device that was removed, somebody who
// has less than they had, or an API key that was stopped. The host helps them, and the person says no to
// each question. The same steps with an honest host ask nothing.
import { another , expect , signIn , test } from "./fixtures.js";
import { answering , keyFor , listed , make , openApp , pressStop , read , run , share , together } from "./share.js";

test.use( { isAlone: "signers" } );
test.setTimeout( 120_000 );

const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );
const remove = ( frame , id ) => run( frame , ( id ) => host.docs.delete( "cards" , id ).then( () => "" ) , id );
const restore = ( frame , id ) => run( frame , ( id ) => host.docs.restore( "cards" , id ).then( () => "" ) , id );
const data = ( frame , id ) => run( frame , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data ) , id );
const fresh = async ( page , host , id ) => data( await openApp( page , host ) , id );
const hears = ( page ) => page.evaluate( () => { Page.current.hears = true; } );
const undo = ( page ) => page.evaluate( () => Undo.press( "undo" ) );
const told = ( page ) => page.evaluate( () => document.querySelector( "#manage-said .host-message" )?.textContent ?? "" );
const watch = ( page ) => page.evaluate( () => {
	window.asked = [];
	Ask.show = async ( heading , text ) => { window.asked.push( text ); return false; };
});
const asked = ( page ) => page.evaluate( () => window.asked );

async function ask( host , key , verb , input ) {
	const answer = await fetch( `${host.address}/_host/api` , { method: "POST" , headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` } , body: JSON.stringify( { verb , input } ) } );
	const { error , result } = await answer.json();
	expect( error ).toBeUndefined();
	return result;
}

// removed gives the account a new key. In `window.old` is what a device can do that has the one before.
const removed = ( page ) => page.evaluate( async () => {
	const page = Page.current;
	const collection = page.collections.find( ( { name } ) => name === "cards" );
	await Docs.sync( page , collection );
	const copy = Docs.copy( page , collection );
	const number = copy.keys.newest;
	const key = copy.keys.all.get( number );
	const [ { signer } , secret ] = [ key , Keys.forCollection( key , copy.id ).slice() ];
	await Owner.open();
	await Owner.renew( () => false , [] , true );
	await copy.open( true );
	const wrap = ( uuid ) => {
		const key = Crypt.random( 32 );
		return [ key , Crypt.seal( secret , "doc.key.account" , [ copy.id , uuid , number ] , key ) ];
	};
	window.old = {
		copy,
		async note( { uuid } , action , revision , changes ) {
			const [ key , wrapped ] = wrap( uuid );
			const bytes = Crypt.seal( key , "doc.undo" , [ uuid , revision , action ] , Crypt.utf8( JSON.stringify( { name: "x" , changes } ) ) );
			const signature = await Crypt.sign( signer , "doc.undo" , copy.noteFields( { uuid , sealed: { action , key_number: number } } , revision , bytes ) );
			return { action , revision , key: Crypt.base64( wrapped ) , key_number: number , note: Crypt.base64( bytes ) , signature: Crypt.base64( signature ) , delete_at: {} };
		},
		async state( { id , uuid , owner , created_at , changed_at } , revision , data ) {
			const [ key , wrapped ] = wrap( uuid );
			const body = Crypt.seal( key , "doc.body" , [ uuid , revision ] , Crypt.utf8( JSON.stringify( data ) ) );
			const next = { id , uuid , revision , deleted: false , owner , created_at , changed_at };
			const sealed = { action: Transport.newId() , key: Crypt.base64( wrapped ) , key_number: number , body: Crypt.base64( body ) };
			sealed.signature = Crypt.base64( await Crypt.sign( signer , "doc.change" , copy.fields( next , sealed , wrapped , body ) ) );
			return { ...next , sealed };
		},
	};
	return copy.keys.newest > number;
});

for ( const lie of [ "" , "writes" , "deletes" ] ) test( `undo with ${lie ? `a note by a removed device that ${lie}` : "the note that it had"}` , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	await hears( owner );
	const id = `undo-${lie}`;
	await make( mine , id );
	expect( await removed( owner ) ).toBe( true );
	await set( mine , id , "my change" );
	await watch( owner );
	await owner.evaluate( ( [ id , lie ] ) => {
		const { ask } = Undo;
		Undo.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			if ( verb !== "actions.undo" || !answer.docs || !lie ) return answer;
			const changes = lie === "deletes" ? [ { kind: "made" } ] : [ { kind: "removed" , path: "lines" , items: [ { at: 0 , value: "written by the host" } ] , length: 0 , made: 0 , is_new: false } ];
			const { item } = window.old.copy.find( id );
			return { ...answer , docs: await Promise.all( answer.docs.map( async ( one ) => ( { ...one , notes: await Promise.all( one.notes.map( async ( was ) => ( { ...await window.old.note( item , was.action , was.revision , changes ) , delete_at: was.delete_at } ) ) ) } ) ) ) };
		};
	} , [ id , lie ] );
	await undo( owner );
	expect( await asked( owner ) ).toEqual( [] );
	expect( await fresh( owner , host , id ) ).toEqual( { title: lie ? "my change" : id , lines: [] } );
});

test( "undoing what was done before a device was removed asks" , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	await hears( owner );
	await make( mine , "older" );
	await set( mine , "older" , "second" );
	await removed( owner );
	await watch( owner );
	expect( await undo( owner ) ).toBe( false );
	expect( await asked( owner ) ).toHaveLength( 1 );
	await owner.evaluate( () => { Ask.show = async () => true; } );
	expect( await undo( owner ) ).toBe( true );
	expect( await read( mine , "older" ) ).toBe( "older" );
});

for ( const isLying of [ false , true ] ) test( `a dropped change with ${isLying ? "a note by a removed device" : "no note"} is not saved` , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	const id = `dropped-${isLying}`;
	await make( mine , id );
	await set( mine , id , "second" );
	await set( mine , id , "third" );
	await removed( owner );
	await owner.evaluate( ( [ id , isLying ] ) => {
		const { send } = Page;
		let action;
		Page.send = async function( page , request , ...rest ) {
			if ( request.verb !== "docs.batch" ) return send.call( this , page , request , ...rest );
			action = request.action_id;
			return Transport.failed( 409 , "already_saved" , "This change was saved before." , { source: "host" } );
		};
		if ( !isLying ) return;
		const { ask } = Undo;
		Undo.ask = async function( page , verb , ...rest ) {
			if ( verb !== "docs.since" ) return ask.call( this , page , verb , ...rest );
			const { item } = window.old.copy.find( id );
			return { docs: [ { uuid: item.uuid , notes: [ await window.old.note( item , action , item.revision - 1 , [ { kind: "deleted" } ] ) ] } ] , time: new Date().toISOString() , next: "" };
		};
	} , [ id , isLying ] );
	expect( await set( mine , id , "my change" ) ).toBe( "bad_doc" );
	expect( await fresh( owner , host , id ) ).toEqual( { title: "third" , lines: [] } );
});

for ( const isLying of [ false , true ] ) for ( const isChanged of [ false , true ] ) test( `a batch of which the host ${isLying ? "kept half" : "lost the answer"}${isChanged ? ", and the doc changed since" : ""}` , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	const id = `batch-${isLying}-${isChanged}`;
	await make( mine , id );
	const page = await owner.context().newPage();
	const two = await openApp( page , host );
	await owner.exposeFunction( "elsewhere" , () => isChanged ? run( two , ( id ) => host.docs.set( "cards" , id , { more: 1 } ).then( () => "" ) , id ) : "" );
	await owner.evaluate( ( isLying ) => {
		const { send } = Page;
		let isFirst = true;
		Page.send = async function( page , request , ...rest ) {
			if ( request.verb !== "docs.batch" || !isFirst ) return send.call( this , page , request , ...rest );
			isFirst = false;
			const { changes } = request.input;
			await send.call( this , page , { ...request , input: { ...request.input , changes: isLying ? changes.slice( 0 , 1 ) : changes } } , ...rest );
			await window.elsewhere();
			return Transport.failed( 0 , "unreachable" , "lost" , { source: "browser" } );
		};
	} , isLying );
	const wrote = await run( mine , ( id ) => host.docs.batch( [ { verb: "docs.set" , input: { collection: "cards" , id , fields: { title: "one" } } } , { verb: "docs.add_to_list" , input: { collection: "cards" , id , field: "lines" , items: [ "two" ] } } ] ).then( () => "" ) , id );
	expect( wrote ).toBe( isLying ? "bad_doc" : "" );
	expect( await fresh( owner , host , id ) ).toEqual( { title: "one" , lines: isLying ? [] : [ "two" ] , ...isChanged && { more: 1 } } );
	await page.close();
});

for ( const way of [ "going back" , "restoring" , "restoring in a new browser" ] ) for ( const isLying of [ false , true ] ) test( `${way} ${isLying ? "to a state that a removed device signed" : "to the state that was there"}` , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	const id = `back-${way.replaceAll( " " , "-" )}-${isLying}`;
	await make( mine , id );
	await removed( owner );
	await set( mine , id , "after the removal" );
	await remove( mine , id );
	if ( way === "going back" ) {
		await restore( mine , id );
		await set( mine , id , "last" );
	}
	await watch( owner );
	await owner.evaluate( ( [ id , way , isLying ] ) => {
		const { item } = [ ...window.old.copy.docs.values() ].find( ( { item } ) => item.id === id );
		if ( way === "restoring in a new browser" ) delete item.was;
		const { ask } = Docs;
		Docs.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			if ( ![ "docs.copies" , "docs.trash" ].includes( verb ) || !isLying ) return answer;
			return { ...answer , items: await Promise.all( answer.items.map( async ( one ) => one.id === id ? { ...one , ...await window.old.state( item , one.revision , { title: "written by the host" , lines: [] } ) } : one ) ) };
		};
	} , [ id , way , isLying ] );
	const back = way === "going back" ? await run( mine , async ( id ) => { await host.docs.goBack( "cards" , id , ( await host.docs.copies( "cards" , id ) ).items[ 0 ].revision ); return ""; } , id ) : await restore( mine , id );
	expect( back ).toBe( !isLying ? "" : way === "restoring" ? "bad_doc" : "not_allowed" );
	expect( await asked( owner ) ).toHaveLength( isLying && way !== "restoring" ? 1 : 0 );
	const now = await fresh( owner , host , id );
	expect( now?.title ?? now ).toBe( !isLying ? "after the removal" : way === "going back" ? "last" : "not_found" );
});

for ( const after of [ "add" , "read" , "nothing" ] ) for ( const isLying of [ false , true ] ) test( `undo with ${isLying ? "a note by" : "a doc of"} somebody who can now do ${after}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , theirs , other } ) => {
		const id = `member-${after}-${isLying}`;
		await hears( owner );
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "change" } ] ) );
		await read( theirs , id );
		await page.evaluate( ( id ) => {
			const page = Page.current;
			const copy = Docs.copy( page , page.collections.find( ( { name } ) => name === "cards" ) );
			const { item: { uuid , list } } = copy.find( id );
			const secret = copy.lists.forCollection( list.id , list.secret , copy.id ).slice();
			window.forge = async ( action , revision ) => {
				const [ key_number , key , by ] = [ copy.keys.newest , Crypt.random( 32 ) , page.me.id ];
				const changes = [ { kind: "removed" , path: "lines" , items: [ { at: 0 , value: "written by Alex" } ] , length: 0 , made: 0 , is_new: false } ];
				const wrapped = Crypt.seal( secret , "doc.key.list" , [ copy.id , uuid , list.id , list.secret ] , key );
				const bytes = Crypt.seal( key , "doc.undo" , [ uuid , revision , action ] , Crypt.utf8( JSON.stringify( { name: "x" , changes } ) ) );
				const signature = await Crypt.sign( copy.keys.all.get( key_number ).signer , "doc.shared-undo" , copy.noteFields( { uuid , list , by , sealed: { action , key_number } } , revision , bytes ) );
				return { action , revision , key: Crypt.base64( wrapped ) , key_number , note: Crypt.base64( bytes ) , signature: Crypt.base64( signature ) , list , by };
			};
		} , id );
		if ( after === "nothing" ) await run( mine , ( id , account ) => host.docs.unshare( "cards" , id , { account } ).then( () => "" ) , id , other );
		else await share( mine , id , [ { account: other , can: after } ] );
		await set( mine , id , "my change" );
		await owner.exposeFunction( "forged" , ( ...all ) => page.evaluate( ( all ) => window.forge( ...all ) , all ) );
		await watch( owner );
		await owner.evaluate( ( isLying ) => {
			const { ask } = Undo;
			Undo.ask = async function( page , verb , ...rest ) {
				const answer = await ask.call( this , page , verb , ...rest );
				if ( verb !== "actions.undo" || !answer.docs || !isLying ) return answer;
				return { ...answer , docs: await Promise.all( answer.docs.map( async ( one ) => ( { ...one , notes: await Promise.all( one.notes.map( async ( was ) => ( { ...await window.forged( was.action , was.revision ) , delete_at: was.delete_at } ) ) ) } ) ) ) };
			};
		} , isLying );
		expect( await undo( owner ) ).toBe( !isLying );
		expect( await asked( owner ) ).toEqual( [] );
		expect( await fresh( owner , host , id ) ).toEqual( { title: isLying ? "my change" : id , lines: [] } );
	});
});

for ( const way of [ "undo" , "restore" ] ) for ( const isBad of [ false , true ] ) test( `${way} of a deleted doc that somebody who may only add ${isBad ? "tampered with" : "added to"}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , theirs , other } ) => {
		await hears( owner );
		const id = `adder-${way}-${isBad}`;
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "add" } ] ) );
		await read( mine , id );
		if ( isBad ) await page.evaluate( () => { Copy.prototype.checkAdder = async () => {}; } );
		expect( isBad ? await set( theirs , id , "changed by Alex" ) : await run( theirs , ( id ) => host.docs.addToList( "cards" , id , "lines" , [ "added" ] ).then( () => "" ) , id ) ).toBe( "" );
		const right = { title: id , lines: isBad ? [] : [ "added" ] };
		expect( await data( mine , id ) ).toEqual( right );
		await watch( owner );
		await remove( mine , id );
		if ( way === "undo" ) expect( await undo( owner ) ).toBe( true ); else expect( await restore( mine , id ) ).toBe( "" );
		expect( await asked( owner ) ).toEqual( [] );
		expect( await fresh( owner , host , id ) ).toEqual( right );
		expect( await fresh( page , host , id ) ).toEqual( right );
	});
});

for ( const lie of [ "" , "nothing" , "no shares" , "gave nobody" , "another id" ] ) test( `undo of a share ${lie ? `that the host does not do, ${lie}` : "that the host does"}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		await hears( owner );
		const id = `share-${lie.replaceAll( " " , "-" )}`;
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "read" } ] ) );
		await watch( owner );
		await owner.evaluate( ( lie ) => {
			const { ask } = Undo;
			Undo.ask = async function( page , verb , input , ...rest ) {
				const { undoes , skip_clashes , ...kept } = input;
				if ( verb === "docs.batch" && lie ) {
					const changes = kept.changes.filter( ( one ) => one.verb !== "docs.undo" );
					return { changed: [] , more: false , is_final: true , ...changes.length > 0 ? await ask.call( this , page , verb , { ...kept , changes } , ...rest ) : { results: [] } };
				}
				const answer = await ask.call( this , page , verb , input , ...rest );
				if ( verb !== "actions.undo" || !lie ) return answer;
				if ( lie === "nothing" ) return { changed: [] , more: false };
				if ( lie === "no shares" ) return { ...answer , shares: [] };
				return { ...answer , shares: answer.shares.map( ( one ) => ( { ...one , share: { ...one.share , ...lie === "another id" ? { id: "nothing-here" } : { gave: [] } } } ) ) };
			};
		} , lie );
		await undo( owner );
		const said = await told( owner );
		if ( lie ) expect( said ).toContain( "still shared with Alex" ); else expect( said ).toContain( "Undone" );
		expect( await read( await openApp( page , host ) , id ) ).toBe( lie ? id : "not_found" );
	});
});

for ( const isLying of [ false , true ] ) test( `undo ${isLying ? "asks before a doc gets an end that the host names" : "leaves a doc without an end"}` , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	await hears( owner );
	const id = `end-${isLying}`;
	await make( mine , id );
	await set( mine , id , "second" );
	await watch( owner );
	await owner.evaluate( ( isLying ) => {
		const { ask } = Undo;
		Undo.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			if ( verb !== "actions.undo" || !answer.docs || !isLying ) return answer;
			const before = new Date( Date.now() + 60_000 ).toISOString().replace( /\.\d+Z/ , "Z" );
			return { ...answer , docs: answer.docs.map( ( one ) => ( { ...one , notes: one.notes.map( ( note ) => ( { ...note , delete_at: { before , after: null } } ) ) } ) ) };
		};
	} , isLying );
	expect( await undo( owner ) ).toBe( !isLying );
	const said = await asked( owner );
	expect( said ).toHaveLength( isLying ? 1 : 0 );
	if ( isLying ) expect( said[ 0 ] ).toContain( "deleted by itself" );
	expect( await read( mine , id ) ).toBe( isLying ? "second" : id );
});

for ( const isMade of [ true , false ] ) test( `a doc that a key ${isMade ? "made" : "changed"} and whose time is over breaks nothing once the key is stopped` , async ( { owner , browser , host } ) => {
	const name = `Ends ${isMade}`;
	const [ id , other ] = [ `over-${isMade}` , `over-other-${isMade}` ];
	const until = () => new Date( Date.now() + 9000 ).toISOString();
	const before = await openApp( owner , host );
	await make( before , other );
	if ( !isMade ) await make( before , id );
	const key = await keyFor( owner , host , name , "write" );
	const next = await keyFor( owner , host , `Next ${isMade}` , "write" );
	await openApp( owner , host );
	await owner.evaluate( () => Granting.keepUp( Page.current , {} ) );
	const end = until();
	if ( isMade ) await ask( host , key , "docs.create" , { collection: "cards" , id , data: { title: "by the key" , lines: [] } , delete_at: end } );
	else await ask( host , key , "docs.set" , { collection: "cards" , id , fields: { title: "by the key" } , delete_at: end } );
	await ask( host , next , "docs.set" , { collection: "cards" , id: other , fields: { title: "by the next" } } );
	await new Promise( ( resolve ) => { setTimeout( resolve , Math.max( 0 , Date.parse( end ) - Date.now() ) + 2500 ); } );
	await owner.goto( `${host.address}/_host/keys` );
	await pressStop( owner , name );
	await another( browser , async ( page ) => {
		await signIn( page , await host.link() );
		const frame = await openApp( page , host );
		await hears( page );
		const there = await listed( frame );
		expect( there ).toContain( other );
		expect( there ).not.toContain( id );
		await make( frame , `${id}-new` );
		expect( await undo( page ) ).toBe( true );
		// Another key can be stopped too.
		await page.goto( `${host.address}/_host/keys` );
		await pressStop( page , `Next ${isMade}` );
		await expect( page.locator( "#manage-said" ) ).toContainText( "The key is stopped." );
		expect( await read( await openApp( page , host ) , other ) ).toBe( "by the next" );
	});
	expect( await listed( await openApp( owner , host ) ) ).not.toContain( id );
});
