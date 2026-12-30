// What a dishonest host could say to a browser, about keys, collections, instances and people. Here it
// answers what is not so, and the browser goes by what it knows itself.
import { expect , linkOf , signIn , test } from "./fixtures.js";
import { allow , answering , keyFor , listed , make , openApp , pressStop , read , run , settle , share , together } from "./share.js";

test.use( { isAlone: "dishonest" } );

const cards = ( more ) => ( { collection: "cards" , ...more } );
async function ask( host , key , verb , input = {} ) {
	const answer = await fetch( `${host.address}/_host/api` , { method: "POST" , headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` } , body: JSON.stringify( { verb , input } ) } );
	const { result , error } = await answer.json();
	return error?.code ?? result;
}

async function removeHere( page , host , name ) {
	await page.goto( `${host.address}/_host/people` );
	const body = page.locator( "#manage-body" );
	await body.locator( "button.shell-row" , { hasText: name } ).click();
	await body.getByRole( "button" , { name: "Remove from this instance" , exact: true } ).click();
	await body.getByRole( "button" , { name: "Press again" } ).click();
	await expect( page.locator( "#manage-said" ) ).not.toBeEmpty();
}

// tools puts into the page what a host can do that kept the secret of a key from one call.
const tools = ( page , key ) => page.evaluate( async ( key ) => {
	// A page can be there before what seals has started.
	while ( Crypt.trouble ) await new Promise( ( resolve ) => { setTimeout( resolve , 20 ); } );
	const [ , id , text ] = key.split( "." );
	const secret = Crypt.fromBase64( text );
	const signer = await Crypt.signer( Crypt.subkey( secret , "key.sign" ) );
	const box = Crypt.boxPair( Crypt.subkey( secret , "key.box" ) );
	window.evil = {
		id,
		open: ( one ) => Crypt.openBox( box , "key.subkeys" , [ id , one.whose , one.number , one.item ] , Crypt.fromBase64( one.sealed ) ),
		// state makes one state of a doc, signed as the key, with the key of the collection that the key got.
		async state( copy , item , collectionKey , number , data , revision , deleted ) {
			const { uuid } = item;
			const docKey = Crypt.random( 32 );
			const wrapped = Crypt.seal( collectionKey , "doc.key.account" , [ copy.id , uuid , number ] , docKey );
			const body = Crypt.seal( docKey , "doc.body" , [ uuid , revision ] , Crypt.utf8( JSON.stringify( data ) ) );
			const next = { id: item.id , uuid , revision , deleted , owner: item.owner , created_at: item.created_at , changed_at: new Date().toISOString() };
			const sealed = { action: Transport.newId() , key: Crypt.base64( wrapped ) , key_number: number , body: Crypt.base64( body ) , right: id };
			sealed.signature = Crypt.base64( await Crypt.sign( signer.key , "doc.change" , copy.fields( next , sealed , wrapped , body ) ) );
			return { ...next , mode: "end-to-end" , sealed };
		},
	};
} , key );

test( "a stopped key is off the list, whatever the host says" , async ( { owner , host } ) => {
	await make( await openApp( owner , host ) , "one" );
	const key = await keyFor( owner , host , "Hidden" , "write" );
	expect( ( await ask( host , key , "docs.set" , cards( { id: "one" , fields: { title: "by the key" } } ) ) ).id ).toBe( "one" );
	await owner.goto( `${host.address}/_host/keys` );
	await tools( owner , key );
	await owner.evaluate( () => {
		const { ask } = Docs;
		window.saved = [];
		// The host does not say that a key ended.
		Docs.ask = async function( page , verb , input , ...rest ) {
			if ( verb === "rights.save" && input.subkeys ) window.saved.push( ...input.subkeys );
			const answer = await ask.call( this , page , verb , input , ...rest );
			if ( verb === "rights.read" ) {
				window.told = answer;
				window.right ??= answer.rights.find( ( one ) => one.id === window.evil.id );
				return { ...answer , ended: [] , docs: [] , rights: window.wants ? window.wants( answer ) : answer.rights };
			}
			return answer;
		};
	});
	await pressStop( owner , "Hidden" );
	const found = await owner.evaluate( async () => {
		const me = ( await Transport.send( "api_keys.choices" , {} ) ).accounts[ 0 ].id;
		const page = await Page.openAccount( me );
		const seen = JSON.parse( ( await Store.kept( "rights" , me ) ).text );
		const said = { onList: Object.hasOwn( seen.rights , window.evil.id ) , honestHostSaidEnded: null };
		const collection = page.collections.find( ( { name } ) => name === "cards" );
		await Docs.sync( page , collection );
		const copy = Docs.copy( page , collection );
		const { item } = copy.find( "one" );
		const { rights , rights_lists } = await Docs.ask( page , "docs.changes" , { collection: "cards" , after: "" } );
		said.honestHostSaidEnded = ( await Docs.ask( page , "rights.read" , {} ) , window.told.ended.map( ( { id } ) => id ).includes( window.evil.id ) );
		// It asks for the newest key of the collection for the stopped key.
		const number = copy.keys.newest;
		const { right } = window;
		window.wants = () => [ { id: window.evil.id , text: right.text , wanted: [ { account: me , number , collections: [ copy.id ] , docs: [] } ] } ];
		window.saved.length = 0;
		await Granting.keepUp( page , {} ).catch( () => {} );
		window.wants = null;
		const got = window.saved.find( ( one ) => one.item === copy.id );
		said.browserSealedForStoppedKey = Boolean( got );
		if ( got ) {
			const opened = window.evil.open( got );
			said.opensCollection = Crypt.base64( opened ) === Crypt.base64( Keys.forCollection( copy.keys.all.get( number ) , copy.id ) );
			const forged = await window.evil.state( copy , item , opened , number , { title: "written by the host" , lines: [] } , item.revision + 1 , false );
			await copy.take( { items: [ forged ] , rights , rights_lists } , ++Copy.clock , false ).catch( ( error ) => { said.refused = error.code; } );
			said.title = copy.dataOf( copy.find( "one" ) ).title;
		}
		return said;
	});
	expect( found ).toMatchObject( { onList: false , browserSealedForStoppedKey: false } );
});

test( "a key that was stopped honestly deletes nothing after that, and plants nothing" , async ( { owner , host } ) => {
	await make( await openApp( owner , host ) , "two" );
	const key = await keyFor( owner , host , "Honest" , "write" );
	await openApp( owner , host );
	// What the host has from before.
	const kept = await owner.evaluate( async ( id ) => {
		const { rights } = await Docs.ask( Page.current , "rights.read" , {} );
		return rights.find( ( one ) => one.id === id );
	} , key.split( "." )[ 1 ] );
	await owner.goto( `${host.address}/_host/keys` );
	await pressStop( owner , "Honest" );
	await openApp( owner , host );
	await tools( owner , key );
	const found = await owner.evaluate( async ( kept ) => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Docs.sync( page , collection );
		const copy = Docs.copy( page , collection );
		const { item } = copy.find( "two" );
		// This browser has seen the list without the key.
		await Granting.keepUp( page , {} );
		await Granting.found( await Granting.open( page ) );
		const list = JSON.parse( ( await Granting.newest( page.me.id , null , null ) ).text );
		const said = { onList: Object.hasOwn( list.rights , window.evil.id ) , hasText: Boolean( kept?.text ) };
		const number = copy.keys.newest;
		// The key got this one while it still counted, and stopping it changes none.
		const collectionKey = Keys.forCollection( copy.keys.all.get( number ) , copy.id );
		const given = { rights: { [ window.evil.id ]: { text: kept.text , signature: kept.signature , key_number: kept.key_number ?? number } } , rights_lists: {} };
		const make = ( title , more , deleted ) => window.evil.state( copy , item , collectionKey , number , { title , lines: [] } , item.revision + more , deleted );
		const changed = await make( "a change" , 1 , false );
		said.changeCounts = await copy.isSigned( changed , copy.proofsOf( given ) );
		const [ planted , gone ] = [ await make( "planted by the host" , 1 , false ) , await make( "x" , 2 , true ) ];
		await copy.take( { items: [ gone ] , ...given } , ++Copy.clock , false ).catch( ( error ) => { said.refused = error.code; } );
		said.isDeleted = !copy.find( "two" );
		// Where the doc was deleted by its account, what is planted is not what it was.
		await Docs.answer( page , { verb: "docs.delete" , input: { collection: "cards" , id: "two" } , action_id: Transport.newId() } );
		const { ask } = Docs;
		Docs.ask = async ( ...values ) => {
			const answer = await ask.apply( Docs , values );
			return values[ 1 ] === "docs.trash" ? { ...answer , ...given , items: [ planted ] } : answer;
		};
		said.restored = ( await Docs.answer( page , { verb: "docs.restore" , input: { collection: "cards" , id: "two" } , action_id: Transport.newId() } ) ).error?.code ?? "restored";
		Docs.ask = ask;
		return said;
	} , kept );
	expect( found ).toMatchObject( { onList: false , changeCounts: false , isDeleted: false , restored: "bad_doc" } );
});

test( "a webhook gets a right only for what was picked" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const count = () => owner.evaluate( async () => {
		const { list } = await Docs.ask( Page.current , "rights.read" , {} );
		return list ? Object.keys( JSON.parse( list.text ).rights ).length : 0;
	});
	const before = await count();
	await owner.goto( `${host.address}/_host/people` );
	const body = owner.locator( "#manage-body" );
	await body.getByRole( "button" , { name: "Add an incoming webhook" } ).click();
	await body.getByLabel( "Name" , { exact: true } ).fill( "nothing" );
	await body.getByLabel( "App" , { exact: true } ).selectOption( { label: "Test" } );
	await body.getByLabel( "What runs" ).selectOption( "test/lambdas/hook" );
	await body.getByLabel( "cards" , { exact: true } ).selectOption( "no" );
	await owner.evaluate( () => {
		const { send } = Transport;
		Transport.send = async function( verb , input , ...rest ) {
			if ( verb !== "hooks.save" ) return send.call( this , verb , input , ...rest );
			window.picked = input.collections;
			// The host answers as if this had been ticked.
			return window.answered = await send.call( this , verb , { ...input , collections: { cards: "add" } } , ...rest );
		};
	});
	await body.getByRole( "button" , { name: "Save" } ).click();
	await expect( owner.locator( "body" ) ).toContainText( "The host asked for more than was picked here" );
	const picked = await owner.evaluate( () => window.picked );
	await openApp( owner , host );
	const after = await count();
	expect( picked ).toEqual( {} );
	expect( after ).toBe( before );
});

test( "a key gets a right only for the collection that was ticked" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const ids = await owner.evaluate( async () => ( await Docs.ask( Page.current , "rights.read" , {} ) ).collections );
	const other = Object.keys( ids ).find( ( name ) => name !== "cards" );
	expect( other ).toBeTruthy();
	await owner.goto( `${host.address}/_host/keys` );
	const body = owner.locator( "#manage-body" );
	const button = body.getByRole( "button" , { name: "Make a key" , exact: true } );
	await button.click();
	await body.getByLabel( "Name" , { exact: true } ).fill( "Swapped" );
	await body.getByLabel( "What it can open" ).selectOption( "ticked" );
	await body.getByLabel( "cards" , { exact: true } ).selectOption( "read" );
	await owner.evaluate( ( other ) => {
		const { ask } = Docs;
		Docs.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			return verb === "rights.read" ? { ...answer , collections: { ...answer.collections , cards: answer.collections[ other ] } } : answer;
		};
	} , other );
	const signed = () => owner.evaluate( async () => {
		const me = ( await Transport.send( "api_keys.choices" , {} ) ).accounts[ 0 ].id;
		const { rights } = await Docs.ask( await Page.openAccount( me ) , "rights.read" , {} );
		return rights.length;
	});
	const before = await signed();
	await button.click();
	const ask = owner.locator( "#ask" );
	await expect( ask ).toContainText( "cards is what this browser knows as reports." );
	await owner.locator( "#ask-no" ).click();
	await expect( owner.locator( "body" ) ).toContainText( "Nothing was allowed" );
	expect( await signed() ).toBe( before );
});

test( "an account of a private instance gives the host nothing" , async ( { owner , host } ) => {
	await make( await openApp( owner , host ) , "private" );
	const found = await owner.evaluate( async () => {
		const page = Page.current;
		const real = page.instance.id;
		const open = Transport.newId();
		const { key_number } = Owner.version.list;
		// Signed by the owner: only another instance is convenient.
		const text = await Picks.write( { host: { level: "balanced" } , instances: [ { id: open , level: "convenient" } ] , people: [] } , undefined , key_number , Owner.secret );
		const pick = { versions: [ text ] , owner_texts: [] };
		const pair = Crypt.boxPair( Crypt.random( 32 ) );
		const { send } = Transport;
		const { ask } = Docs;
		let given = [];
		const wanted = Docs.copy( page , Docs.collection( page , { collection: "cards" } ) );
		await wanted.open();
		const number = wanted.keys.newest;
		Docs.ask = async function( page , verb , input , ...rest ) {
			if ( verb === "escrow.wanted" ) return { box: Crypt.base64( pair.publicKey ) , keys: [ { account: page.me.id , number , collections: [ wanted.id ] , docs: [] } ] };
			if ( verb === "escrow.save" ) { given = input.keys; return {}; }
			return ask.call( this , page , verb , input , ...rest );
		};
		const giveAs = async ( instance ) => {
			given = [];
			Transport.send = async function( verb , ...rest ) {
				const answer = await send.call( this , verb , ...rest );
				return verb === "api_keys.page" ? { ...answer , pick , instance: { ...answer.instance , id: instance } } : answer;
			};
			let opened;
			try { opened = await Page.openAccount( page.me.id ); } catch ( error ) { return error.code; }
			await Picks.give( opened , await Sharing.open( opened ) );
			if ( given.length === 0 ) return "nothing";
			const inside = JSON.parse( new TextDecoder().decode( Crypt.openBox( pair , "escrow.keys" , [ instance , page.me.id , number ] , Crypt.fromBase64( given[ 0 ].sealed ) ) ) );
			return inside.collections[ wanted.id ] === Crypt.base64( Keys.forCollection( wanted.keys.all.get( number ) , wanted.id ) ) ? "the key of cards" : "something";
		};
		const said = { truth: await giveAs( real ) , lie: await giveAs( open ) };
		Object.assign( Transport , { send } );
		Object.assign( Docs , { ask } );
		return said;
	});
	expect( found ).toEqual( { truth: "nothing" , lie: "bad_doc" } );
});

test( "the name of a doc goes to the host only if the person said so" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const found = await owner.evaluate( async () => {
		const { tells_names } = await Transport.send( "notices.count" , {} );
		const { send } = Transport;
		Transport.send = async function( verb , ...rest ) {
			const answer = await send.call( this , verb , ...rest );
			return verb === "notices.count" ? { ...answer , tells_names: true } : answer;
		};
		await Bell.ask();
		Transport.send = send;
		return { tells_names , sent: Page.noticeOf( { text: "Biopsy on Monday" , plain: "A card is due" } ).text };
	});
	expect( found ).toEqual( { tells_names: false , sent: "A card is due" } );
});

test( "whoever was removed is off the lists, whatever the host says" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await make( mine , "ours" );
		await answering( owner , "yes" , () => share( mine , "ours" , [ { account: other , can: "read" } ] ) );
		await removeHere( owner , host , "Alex" );
		// The host leaves out of its answers that somebody is gone.
		const found = await owner.evaluate( async ( other ) => {
			const me = ( await Transport.send( "api_keys.choices" , {} ) ).accounts[ 0 ].id;
			const page = await Page.openAccount( me );
			const context = await Sharing.open( page );
			const due = await context.ask( "lists.due" , {} );
			const collection = page.collections.find( ( { name } ) => name === "cards" );
			await Docs.sync( page , collection );
			const id = Docs.copy( page , collection ).find( "ours" ).item.list.id;
			const members = () => context.lists.newest( id ).members.map( ( { account } ) => account );
			await context.lists.load( context.ask , [ { id } ] , true );
			const honest = due.items.find( ( one ) => one.id === id );
			await Sharing.renew( page , context , { ...honest , id , due: false , gone: [] , waiting: [] } );
			return { stillMember: members().includes( other ) , secret: context.lists.newest( id ).secret.number };
		} , other );
		expect( found.stillMember ).toBe( false );
	});
});

test( "the browser that stopped a key takes no list from before that" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const key = await keyFor( owner , host , "Replayed" , "write" );
	await openApp( owner , host );
	const old = await owner.evaluate( async () => ( await Docs.ask( Page.current , "rights.read" , {} ) ).list );
	await owner.goto( `${host.address}/_host/keys` );
	await pressStop( owner , "Replayed" );
	const found = await owner.evaluate( async ( [ old , id ] ) => {
		const me = ( await Transport.send( "api_keys.choices" , {} ) ).accounts[ 0 ].id;
		const page = await Page.openAccount( me );
		const now = ( await Docs.ask( page , "rights.read" , {} ) ).list;
		const said = { signedWithout: !Object.hasOwn( JSON.parse( now.text ).rights , id ) };
		const { ask } = Docs;
		Docs.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			return verb === "rights.read" ? { ...answer , list: old , rights: [] , ended: [] , docs: [] } : answer;
		};
		said.old = await Granting.found( await Granting.open( page ) ).then( ( { list } ) => Object.hasOwn( list.rights , id ) ? "taken, with the key" : "taken" , ( error ) => error.code );
		Docs.ask = ask;
		return said;
	} , [ old , key.split( "." )[ 1 ] ] );
	expect( found ).toEqual( { signedWithout: true , old: "bad_doc" } );
});

test( "what a key deleted stays deleted once it is stopped" , async ( { owner , host } ) => {
	let frame = await openApp( owner , host );
	await make( frame , "swept" );
	const key = await keyFor( owner , host , "Sweeper" , "write" );
	const before = await openApp( owner , host ).then( () => owner.evaluate( async () => {
		const collection = Docs.collection( Page.current , { collection: "cards" } );
		await Docs.sync( Page.current , collection );
		return Docs.copy( Page.current , collection ).find( "swept" ).item;
	}));
	await ask( host , key , "docs.delete" , cards( { id: "swept" } ) );
	await owner.goto( `${host.address}/_host/keys` );
	await pressStop( owner , "Sweeper" );
	frame = await openApp( owner , host );
	// Another browser had it from before that, and comes back only now.
	const found = await owner.evaluate( async ( before ) => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Docs.sync( page , collection );
		const copy = Docs.copy( page , collection );
		const answer = await Docs.ask( page , "docs.changes" , { collection: "cards" , after: "" } );
		const item = answer.items.find( ( { uuid } ) => uuid === before.uuid );
		const takes = async ( sealed ) => {
			copy.docs.delete( before.uuid );
			copy.put( before );
			await copy.take( { ...answer , items: [ { ...item , sealed } ] } , ++Copy.clock , false );
			return !copy.find( "swept" );
		};
		const { confirmed , ...without } = item.sealed;
		const said = { isConfirmed: Boolean( confirmed ) , without: await takes( without ) };
		said.with = await takes( item.sealed );
		return said;
	} , before );
	expect( found ).toEqual( { isConfirmed: true , without: false , with: true } );
	await run( frame , () => host.docs.restore( "cards" , "swept" ) );
	expect( await read( frame , "swept" ) ).toBe( "swept" );
});

test( "a removed device and the host get no new keys and change nothing" , async ( { owner , host } ) => {
	await make( await openApp( owner , host ) , "later" );
	const found = await owner.evaluate( async () => {
		const page = Page.current;
		const me = page.me.id;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Docs.sync( page , collection );
		const copy = Docs.copy( page , collection );
		const said = {};
		const { list: had } = await Docs.ask( page , "rights.read" , {} );
		const keys = await Keys.of( me );
		// What a device has that is removed after this.
		const old = { number: keys.newest , signer: keys.all.get( keys.newest ).signer };
		await Owner.open();
		await Owner.renew( () => false , [] , true );
		await copy.open( true );
		said.numbers = [ old.number , copy.keys.newest ];
		const saved = await Docs.answer( page , { verb: "docs.set" , input: { collection: "cards" , id: "later" , fields: { title: "written after the removal" } } , action_id: Transport.newId() } );
		said.saved = saved.error?.code ?? "ok";
		const before = copy.find( "later" ).item;
		said.docKeyNumber = before.sealed.key_number;

		// A plain change with the old key is refused.
		const forge = async ( deleted , more , sign ) => {
			const item = { id: before.id , uuid: before.uuid , revision: before.revision + 1 , deleted , owner: before.owner , mode: "end-to-end" , created_at: before.created_at , changed_at: before.changed_at };
			const sealed = { action: Transport.newId() , key: before.sealed.key , key_number: old.number , body: before.sealed.body , signature: Crypt.base64( new Uint8Array( 64 ) ) , ...more };
			await sign( { ...item , sealed } , sealed );
			return { ...item , sealed };
		};
		const by = async ( item ) => Crypt.base64( await Crypt.sign( old.signer , ...copy.statement( item ) ) );
		const takes = async ( item , given = {} ) => {
			let code = "taken";
			await copy.take( { items: [ item ] , ...given } , ++Copy.clock , false ).catch( ( error ) => { code = error.code ?? String( error ); } );
			const doc = copy.find( "later" );
			const now = doc ? copy.dataOf( doc ).title : "gone";
			copy.docs.delete( before.uuid ); copy.put( before );
			return [ code , now ];
		};
		said.plainDelete = await takes( await forge( true , {} , async ( item , sealed ) => { sealed.signature = await by( item ); } ) );
		said.confirmedDelete = await takes( await forge( true , { right: Transport.newId() } , async ( item , sealed ) => { sealed.confirmed = { key_number: old.number , signature: await by( item ) }; } ) );

		// A right and a list signed with the old key.
		const secret = Crypt.random( 32 );
		const id = Transport.newId();
		const box = Crypt.boxPair( Crypt.subkey( secret , "key.box" ) );
		const evil = await Crypt.signer( Crypt.subkey( secret , "key.sign" ) );
		const text = JSON.stringify( { id , kind: "key" , account: me , sign: Crypt.base64( evil.publicKey ) , box: Crypt.base64( box.publicKey ) , collections: { [ copy.id ]: "change" } } );
		const listText = JSON.stringify( { account: me , number: had ? JSON.parse( had.text ).number + 1 : 1 , previous: had ? Crypt.hashText( had.text ) : null , rights: { [ id ]: Crypt.hashText( text ) } } );
		const signAs = async ( label , text ) => ( { text , key_number: old.number , signature: Crypt.base64( await Crypt.sign( old.signer , label , [ text ] ) ) } );
		const right = await signAs( "account.right" , text );
		const list = await signAs( "account.rights" , listText );
		const { ask } = Docs;
		const sent = [];
		Docs.ask = async function( page , verb , input , ...rest ) {
			if ( verb === "rights.save" ) { sent.push( input ); return {}; }
			const answer = await ask.call( this , page , verb , input , ...rest );
			if ( verb !== "rights.read" ) return answer;
			return { ...answer , list , ended: [] , docs: [] , deletions: [] , rights: [ { id , ...right , wanted: [ { account: me , number: copy.keys.newest , collections: [ copy.id ] , docs: [] } ] } ] };
		};
		// What the browser does by itself a few seconds after a page opened.
		said.keepUp = await Granting.keepUp( page , {} ).then( () => "ok" , ( error ) => error.code ?? String( error ) );
		Docs.ask = ask;
		const got = sent.flatMap( ( { subkeys = [] } ) => subkeys ).find( ( one ) => one.item === copy.id );
		said.sealedNewestForHost = Boolean( got );
		said.signedAgainWithNewKey = sent.some( ( { list , key_number } ) => list && key_number === copy.keys.newest && JSON.parse( list[ 0 ].text ).rights[ id ] );
		if ( got ) {
			const collectionKey = Crypt.openBox( box , "key.subkeys" , [ id , got.whose , got.number , got.item ] , Crypt.fromBase64( got.sealed ) );
			const docKey = Crypt.open( collectionKey , "doc.key.account" , [ copy.id , before.uuid , before.sealed.key_number ] , Crypt.fromBase64( before.sealed.key ) );
			said.hostReads = new TextDecoder().decode( Crypt.open( docKey , "doc.body" , [ before.uuid , before.revision ] , Crypt.fromBase64( before.sealed.body ) ) );
			const newDocKey = Crypt.random( 32 );
			const wrapped = Crypt.seal( collectionKey , "doc.key.account" , [ copy.id , before.uuid , got.number ] , newDocKey );
			const body = Crypt.seal( newDocKey , "doc.body" , [ before.uuid , before.revision + 1 ] , Crypt.utf8( JSON.stringify( { title: "written by the host" , lines: [] } ) ) );
			const item = { id: before.id , uuid: before.uuid , revision: before.revision + 1 , deleted: false , owner: before.owner , created_at: before.created_at , changed_at: before.changed_at };
			const sealed = { action: Transport.newId() , key: Crypt.base64( wrapped ) , key_number: got.number , body: Crypt.base64( body ) , right: id };
			sealed.signature = Crypt.base64( await Crypt.sign( evil.key , "doc.change" , copy.fields( item , sealed , wrapped , body ) ) );
			const now = Granting.lists.get( me );
			said.listNow = now.key_number;
			said.hostWrites = await takes( { ...item , mode: "end-to-end" , sealed } , { rights: { [ id ]: right } , rights_lists: { [ me ]: list } } );
		}
		return said;
	});
	expect( found.numbers[ 1 ] ).toBeGreaterThan( found.numbers[ 0 ] );
	expect( found ).toMatchObject( { saved: "ok" , plainDelete: [ "bad_doc" , "written after the removal" ] , confirmedDelete: [ "bad_doc" , "written after the removal" ] , keepUp: "ok" , sealedNewestForHost: false , signedAgainWithNewKey: false } );
});

test( "nothing counts that the host adds beside what was signed" , async ( { owner , host } ) => {
	const frame = await openApp( owner , host );
	for ( const id of [ "a" , "b" , "c" ] ) await make( frame , id );
	await run( frame , () => host.docs.set( "cards" , "c" , { title: "c2" } ).then( () => "" ) );
	const found = await owner.evaluate( async () => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Docs.sync( page , collection );
		const said = {};
		const { send } = Page;
		let more = null;
		// The host adds something beside what was signed.
		Page.send = async function( ...values ) {
			const envelope = await send.apply( this , values );
			for ( const item of envelope.result?.items ?? [] ) if ( more && more[ item.id ] ) Object.assign( item , more[ item.id ] );
			return envelope;
		};
		const get = async ( id ) => { const { result , error } = await Docs.answer( page , { verb: "docs.get" , input: { collection: "cards" , id } } ); return error?.code ?? result.data.title; };
		const copy = Docs.copy( page , collection );
		// A browser that has not seen these docs yet.
		const fresh = () => { copy.docs.clear(); copy.ids.clear(); copy.position = ""; copy.syncedAt = 0; };
		more = { a: { good: { data: { title: "made up by the host" , lines: [] } } } , b: { lost: true } };
		fresh();
		said.newBrowser = [ await get( "a" ) , await get( "b" ) ];
		const all = await Docs.answer( page , { verb: "docs.list" , input: { collection: "cards" } } );
		if ( all.error ) return { ...said , listed: all.error };
		said.listed = all.result.items.map( ( { id , data } ) => [ id , data.title ] );
		// One that knows them, and gets a change that another device really made.
		more = null; fresh(); await Docs.sync( page , collection );
		if ( !copy.find( "a" ) ) return { ...said , docs: [ ...copy.docs.values() ].map( ( { item } ) => ( { ...item , sealed: null } ) ) , ids: [ ...copy.ids ] };
		const known = structuredClone( copy.find( "a" ).item );
		await Docs.answer( page , { verb: "docs.set" , input: { collection: "cards" , id: "a" , fields: { title: "a real change" } } , action_id: Transport.newId() } );
		copy.docs.delete( known.uuid ); copy.put( known );
		more = { a: { good: { data: { title: "made up by the host" , lines: [] } } } };
		said.knownBrowser = await get( "a" );
		// The person changes something else in it, and the browser signs all of it.
		await Docs.answer( page , { verb: "docs.set" , input: { collection: "cards" , id: "a" , fields: { lines: [ "x" ] } } , action_id: Transport.newId() } );
		more = null; fresh();
		said.signedAfterAnEdit = await get( "a" );
		// The trash, and bringing it back.
		await Docs.answer( page , { verb: "docs.delete" , input: { collection: "cards" , id: "c" } , action_id: Transport.newId() } );
		more = { c: { good: { data: { title: "made up in the trash" , lines: [] } } } };
		const trash = await Docs.answer( page , { verb: "docs.trash" , input: { collection: "cards" } } );
		said.trash = trash.error?.code ?? trash.result.items.map( ( { id , data } ) => [ id , data.title ] );
		const back = await Docs.answer( page , { verb: "docs.restore" , input: { collection: "cards" , id: "c" } , action_id: Transport.newId() } );
		said.restore = back.error?.code ?? "ok";
		Page.send = send; more = null; fresh();
		said.signedAfterRestore = await get( "c" );
		return said;
	});
	expect( found.newBrowser ).toEqual( [ "a" , "b" ] );
	expect( JSON.stringify( found ) ).not.toContain( "made up" );
	expect( found ).toMatchObject( { knownBrowser: "a real change" , signedAfterAnEdit: "a real change" , restore: "ok" , signedAfterRestore: "c2" } );
});

test( "a new browser takes what is there after keys were changed and stopped" , async ( { owner , browser , host } ) => {
	await make( await openApp( owner , host ) , "before" );
	const link = await linkOf( owner , host );
	const context = await browser.newContext();
	try {
		const device = await context.newPage();
		await signIn( device , link );
		const ids = await run( await openApp( device , host ) , () => host.docs.list( "cards" , {} ).then( ( items ) => items.map( ( { id } ) => id ) ) );
		expect( ids ).toContain( "before" );
	} finally {
		await context.close();
	}
});

test( "a key that the host shows as another one is not called stopped" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const key = await keyFor( owner , host , "Swapped ID" , "write" );
	await owner.addInitScript( () => {
		addEventListener( "DOMContentLoaded" , () => {
			const { send } = Transport;
			const other = "00000000-0000-4000-8000-000000000001";
			Transport.send = async function( verb , input , ...rest ) {
				if ( verb === "api_keys.stop" ) { window.stopped = input; return {}; }
				const answer = await send.call( this , verb , input , ...rest );
				if ( verb.startsWith( "api_keys." ) ) for ( const list of Object.values( answer ).filter( Array.isArray ) ) for ( const one of list ) if ( one.name === "Swapped ID" ) one.id = other;
				return answer;
			};
		});
	});
	await owner.goto( `${host.address}/_host/keys` );
	const warning = owner.locator( "#manage-body .alert-warning" );
	const id = key.split( "." )[ 1 ];
	await expect( warning ).toContainText( id );
	await warning.getByRole( "button" , { name: "Take them off" , exact: true } ).click();
	await expect( warning ).toBeHidden();
	const isSigned = await owner.evaluate( async ( id ) => {
		const me = ( await Transport.send( "api_keys.choices" , {} ) ).accounts[ 0 ].id;
		return Object.hasOwn( JSON.parse( ( await Store.kept( "rights" , me ) ).text ).rights , id );
	} , id );
	expect( isSigned ).toBe( false );
});

test( "what a key deleted stays deleted if another app is open when the key ends" , async ( { owner , host } ) => {
	const frame = await openApp( owner , host );
	await make( frame , "ghost" );
	const key = await keyFor( owner , host , "Ends" , "write" );
	await openApp( owner , host );
	await ask( host , key , "docs.delete" , cards( { id: "ghost" } ) );
	// Nobody pressed Stop in this browser: it ended by its date.
	await owner.goto( `${host.address}/notes` );
	await owner.waitForFunction( () => Page.current?.me );
	const before = await owner.evaluate( async ( id ) => {
		// The key ends while no page with cards has seen the deletion.
		await Transport.send( "api_keys.stop" , { id } );
		await Granting.keepUp( Page.current , {} );
		const { list , deletions } = await Docs.ask( Page.current , "rights.read" , {} );
		return { onList: Object.hasOwn( JSON.parse( list.text ).rights , id ) , unconfirmed: deletions.length };
	} , key.split( "." )[ 1 ] );
	const again = await openApp( owner , host );
	const shows = await listed( again );
	await owner.evaluate( () => Granting.keepUp( Page.current , {} ) );
	const after = await owner.evaluate( async () => ( await Docs.ask( Page.current , "rights.read" , {} ) ).deletions.length );
	expect( before ).toEqual( { onList: false , unconfirmed: 0 } );
	expect( shows ).not.toContain( "ghost" );
	expect( after ).toBe( 0 );
});

test( "a change that the host dropped does not count as saved" , async ( { owner , host } ) => {
	const frame = await openApp( owner , host );
	await make( frame , "kept" );
	await owner.evaluate( () => {
		const { send } = Page;
		window.undo = () => { Page.send = send; };
		Page.send = async function( page , request , ...rest ) {
			if ( request.verb !== "docs.batch" ) return send.call( this , page , request , ...rest );
			window.dropped = ( window.dropped ?? 0 ) + 1;
			return Transport.failed( 409 , "already_saved" , "This change was saved before." , { source: "host" } );
		};
	});
	const set = await run( frame , () => host.docs.set( "cards" , "kept" , { title: "my change" } ) );
	const said = await owner.evaluate( () => { window.undo(); return { dropped: window.dropped , waits: Waiting.entries.size }; } );
	expect( said.dropped ).toBeGreaterThan( 0 );
	expect( set ).toBe( "bad_doc" );
	expect( await read( frame , "kept" ) ).toBe( "kept" );
});

test( "the host cannot put its own secret into a key" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const said = await owner.evaluate( async () => {
		const { send } = Transport;
		Transport.send = async function( verb , input , ...rest ) {
			const answer = await send.call( this , verb , input , ...rest );
			return verb === "api_keys.make" ? { ...answer , start: `${answer.start}.${Crypt.base64( Crypt.random( 32 ) )}` } : answer;
		};
		const me = ( await send.call( Transport , "api_keys.choices" , {} ) ).accounts[ 0 ].id;
		return ApiKeys.make( { name: "Four parts" , accounts: [ me ] } ).then( () => "made" , ( error ) => error.code );
	});
	expect( said ).toBe( "bad_doc" );
});

test( "keys go on after the account got new ones, and a list that nobody can prove is asked about" , async ( { owner , host } ) => {
	const frame = await openApp( owner , host );
	await make( frame , "renewed" );
	const key = await keyFor( owner , host , "Goes on" , "write" );
	const id = key.split( "." )[ 1 ];
	await openApp( owner , host );
	const list = () => owner.evaluate( async ( id ) => {
		const { list } = await Docs.ask( Page.current , "rights.read" , {} );
		return { isNewest: list.key_number === ( await Keys.of( Page.current.me.id ) ).newest , isOn: Object.hasOwn( JSON.parse( list.text ).rights , id ) };
	} , id );
	await owner.evaluate( async () => { await Owner.open(); await Owner.renew( () => false , [] , true ); } );
	await expect.poll( list ).toEqual( { isNewest: true , isOn: true } );
	expect( ( await ask( host , key , "docs.set" , cards( { id: "renewed" , fields: { title: "by the key" } } ) ) ).revision ).toBe( 2 );
	expect( await read( await openApp( owner , host ) , "renewed" ) ).toBe( "by the key" );

	// The browser is closed before it signs the list again, and another one goes on.
	await owner.evaluate( async () => {
		Granting.renewed = async () => {};
		await Owner.open();
		await Owner.renew( () => false , [] , true );
	});
	await openApp( owner , host );
	await owner.evaluate( () => Granting.keepUp( Page.current , {} ) );
	expect( await list() ).toEqual( { isNewest: false , isOn: true } );
	await owner.goto( `${host.address}/_host/keys` );
	const warning = owner.locator( "#manage-body .alert-warning" );
	await expect( warning ).toContainText( "Goes on" );
	await warning.getByRole( "button" , { name: "They are mine" , exact: true } ).click();
	await expect( warning ).toBeHidden();
	await openApp( owner , host );
	expect( await list() ).toEqual( { isNewest: true , isOn: true } );
	expect( ( await ask( host , key , "docs.get" , cards( { id: "renewed" } ) ) ).data?.title ).toBe( "by the key" );
});

test( "the warning about unknown keys goes by what was signed" , async ( { owner , host } ) => {
	await make( await openApp( owner , host ) , "b" );
	await keyFor( owner , host , "Unknown" , "write" );
	const warns = ( lie ) => owner.evaluate( async ( lie ) => {
		window.askNow ??= Docs.ask;
		window.sendNow ??= Transport.send;
		Transport.send = async function( verb , ...rest ) {
			const answer = await window.sendNow.call( this , verb , ...rest );
			return verb === "api_keys.list" ? { ...answer , items: [] } : answer;
		};
		Docs.ask = async function( page , verb , ...rest ) {
			const answer = await window.askNow.call( this , page , verb , ...rest );
			if ( verb !== "rights.read" || lie === "none" ) return answer;
			if ( lie === "list" ) return { ...answer , list: { text: JSON.stringify( { account: page.me.id , number: 1 , previous: null , rights: {} } ) , signature: "" , key_number: answer.list.key_number } , rights: [] };
			if ( lie === "missing" ) return { ...answer , list: null , rights: [] };
			return { ...answer , rights: answer.rights.map( ( one ) => ( { ...one , text: JSON.stringify( { ...JSON.parse( one.text ) , kind: "lambda" , lambda: "x/y" , box: undefined , collections: {} } ) } ) ) };
		};
		const card = await ApiKeys.card();
		return card.querySelectorAll( ".alert-warning" ).length;
	} , lie );
	const said = {};
	for ( const lie of [ "none" , "list" , "missing" , "kind" ] ) said[ lie ] = await warns( lie );
	expect( said ).toEqual( { none: 1 , list: 1 , missing: 1 , kind: 1 } );
});

test( "an answer that was held back brings no stopped key back" , async ( { owner , host } ) => {
	const frame = await openApp( owner , host );
	await make( frame , "held" );
	await make( frame , "control" );
	const key = await keyFor( owner , host , "Stopped" , "write" );
	const again = await openApp( owner , host );
	await listed( again );
	await tools( owner , key );
	const said = await owner.evaluate( async () => {
		const page = Page.current;
		const collection = page.collections.find( ( { name } ) => name === "cards" );
		await Docs.sync( page , collection );
		const copy = Docs.copy( page , collection );
		const me = page.me.id;
		const { list , rights } = await Docs.ask( page , "rights.read" , {} );
		const given = { rights: Object.fromEntries( rights.map( ( one ) => [ one.id , one ] ) ) , rights_lists: { [ me ]: list } };
		const number = copy.keys.newest;
		const secret = Keys.forCollection( copy.keys.all.get( number ) , copy.id );
		const forge = async ( id ) => { const { item } = copy.find( id ); return window.evil.state( copy , item , secret , number , { title: "by the stopped key" , lines: [] } , item.revision + 1 , false ); };
		const [ one , control ] = [ await forge( "held" ) , await forge( "control" ) ];
		const isOn = () => Object.hasOwn( JSON.parse( Granting.lists.get( me )?.text ?? "{\"rights\":{}}" ).rights , window.evil.id );
		const said = {};
		const { send } = Transport;
		let release;
		let isHeld = false;
		const held = new Promise( ( resolve ) => { release = resolve; } );
		Transport.send = async function( verb , ...rest ) {
			if ( [ "owner.read" , "app_keys.read" ].includes( verb ) && !isHeld ) { isHeld = true; await held; }
			return send.call( this , verb , ...rest );
		};
		const lie = { rights: given.rights , rights_lists: { [ me ]: { ...list , key_number: 999 } } };
		const taking = copy.take( { items: [ one ] , ...lie } , ++Copy.clock , false ).then( () => "taken" , ( error ) => error.code );
		for ( let left = 100; !isHeld && left > 0; left-- ) await new Promise( ( resolve ) => { setTimeout( resolve , 100 ); } );
		said.isHeld = isHeld;
		await send.call( Transport , "api_keys.stop" , { id: window.evil.id } );
		said.stopped = await Granting.stopped( [ me ] , window.evil.id );
		said.onAfterStop = isOn();
		said.control = await copy.take( { items: [ control ] , ...given } , ++Copy.clock , false ).then( () => "taken" , ( error ) => error.code );
		said.controlTitle = copy.docs.get( control.uuid ) && !copy.isBroken( copy.docs.get( control.uuid ) ) ? copy.dataOf( copy.docs.get( control.uuid ) ).title : "broken";
		release();
		said.taking = await taking;
		said.onAfterRelease = isOn();
		const doc = copy.docs.get( one.uuid );
		said.title = copy.isBroken( doc ) ? "broken" : copy.dataOf( doc ).title;
		// The host names the doc as one that is to be signed again.
		const honest = Docs.ask;
		Docs.ask = async function( page , verb , ...rest ) {
			const answer = await honest.call( this , page , verb , ...rest );
			return verb === "rights.read" ? { ...answer , docs: window.signed ? [] : [ { collection: "cards" , id: "held" , uuid: one.uuid } ] } : answer;
		};
		const { send: sendPage } = Page;
		Page.send = async function( page , request , ...rest ) {
			if ( request.verb !== "docs.batch" ) return sendPage.call( this , page , request , ...rest );
			window.signed = request.input.changes[ 0 ].input;
			return Transport.failed( 409 , "already_saved" , "" , { source: "host" } );
		};
		await Granting.keepUp( page , {} ).catch( ( error ) => { said.keepUp = String( error.code ?? error ); } );
		if ( window.signed ) {
			const { body , key , revision , signature , right , key_number } = window.signed;
			const docKey = Crypt.open( secret , "doc.key.account" , [ copy.id , one.uuid , key_number ] , Crypt.fromBase64( key ) );
			said.signedAgain = { text: new TextDecoder().decode( Crypt.open( docKey , "doc.body" , [ one.uuid , revision ] , Crypt.fromBase64( body ) ) ) , right: right ?? null , isSigned: Boolean( signature ) };
		}
		return said;
	});
	expect( said.signedAgain ).toBe( undefined );
	expect( said ).toMatchObject( { isHeld: true , onAfterStop: false , control: "bad_doc" , onAfterRelease: false , taking: "bad_doc" , title: "held" } );
});

// drops makes the host drop changes and say that it had them before.
const drops = ( page ) => page.evaluate( () => {
	const { send } = Page;
	Page.send = async function( page , request , ...rest ) {
		if ( request.verb !== "docs.batch" ) return send.call( this , page , request , ...rest );
		window.dropped = ( window.dropped ?? 0 ) + 1;
		await window.beat?.();
		return Transport.failed( 409 , "already_saved" , "This change was saved before." , { source: "host" } );
	};
	window.undo = () => { Page.send = send; };
});

test( "a dropped change does not count as saved because somebody else changed the doc" , async ( { owner , host } ) => {
	await make( await openApp( owner , host ) , "d2" );
	const key = await keyFor( owner , host , "Other device" , "write" );
	const frame = await openApp( owner , host );
	expect( await read( frame , "d2" ) ).toBe( "d2" );
	await owner.exposeFunction( "beat" , () => ask( host , key , "docs.set" , cards( { id: "d2" , fields: { title: "somebody else" } } ) ).then( () => null ) );
	await drops( owner );
	const set = await run( frame , () => host.docs.set( "cards" , "d2" , { title: "my change" } ) );
	const said = await owner.evaluate( () => { window.undo(); return { dropped: window.dropped , waits: Waiting.entries.size }; } );
	const title = await read( await openApp( owner , host ) , "d2" );
	expect( said.dropped ).toBeGreaterThan( 0 );
	expect( set ).toBe( "bad_doc" );
	expect( title ).toBe( "somebody else" );
});

test( "a change whose answer got lost counts as saved also if somebody else changed the doc since" , async ( { owner , host } ) => {
	await make( await openApp( owner , host ) , "twice" );
	const key = await keyFor( owner , host , "Other device" , "write" );
	const frame = await openApp( owner , host );
	expect( await read( frame , "twice" ) ).toBe( "twice" );
	await owner.exposeFunction( "beat" , () => ask( host , key , "docs.set" , cards( { id: "twice" , fields: { title: "somebody else" } } ) ).then( () => null ) );
	await owner.evaluate( () => {
		const { send } = Page;
		Page.send = async function( page , request , ...rest ) {
			const answer = await send.call( this , page , request , ...rest );
			if ( request.verb !== "docs.batch" || answer.error ) return answer;
			Page.send = send;
			await window.beat();
			return Transport.failed( 0 , "unreachable" , "lost" , { source: "browser" } );
		};
	});
	expect( await run( frame , () => host.docs.set( "cards" , "twice" , { title: "my change" } ) ) ).toMatchObject( { id: "twice" } );
	expect( await read( await openApp( owner , host ) , "twice" ) ).toBe( "somebody else" );
});

test( "undo asks before it takes back what was not done last here" , async ( { owner , host } ) => {
	let frame = await openApp( owner , host );
	await make( frame , "precious" );
	await owner.evaluate( async () => { await Docs.settle( () => Files.uploads ); const next = await Undo.next( Page.current , "undo" ); window.precious = await Undo.ask( Page.current , "actions.undo" , { action: next.action , skip_clashes: false } ); } );
	await make( frame , "other" );
	await run( frame , () => host.docs.set( "cards" , "other" , { title: "changed" } ).then( () => "" ) );
	const said = await owner.evaluate( async () => {
		const { send } = Page;
		Page.send = async function( page , request , ...rest ) {
			if ( request.verb === "actions.undo" ) return { result: { ...window.precious , action: request.input.action } };
			// The host saves it as it likes.
			const { undoes , skip_clashes , ...input } = request.input;
			const answer = await send.call( this , page , { ...request , input } , ...rest );
			return undoes && answer.result ? { result: { changed: [] , ...answer.result , more: false , is_final: false } } : answer;
		};
		const pressed = Undo.press( "undo" );
		const text = document.getElementById( "ask-text" );
		const no = document.getElementById( "ask-no" );
		for ( let left = 200; left > 0 && !( text.checkVisibility() && !no.disabled ); left-- ) await new Promise( ( resolve ) => { setTimeout( resolve , 50 ); } );
		const asked = text.checkVisibility() && text.textContent;
		if ( asked ) no.click();
		const isDone = await pressed;
		Page.send = send;
		return { isDone , asked };
	});
	frame = await openApp( owner , host );
	const there = await listed( frame );
	expect( there ).toContain( "precious" );
	expect( said ).toEqual( { isDone: false , asked: expect.stringContaining( "precious" ) } );
});

test( "an import leaves a doc that is here, also if the host does not say so" , async ( { owner , host } ) => {
	await make( await openApp( owner , host ) , "existing" );
	await openApp( owner , host );
	const said = await answering( owner , "yes" , () => owner.evaluate( async () => {
		const { send } = Transport;
		const page = Page.current;
		Page.openData = async () => page;
		const { id } = page.collections.find( ( { name } ) => name === "cards" );
		let count = 0;
		Transport.send = async function( verb , ...rest ) {
			if ( verb === "imports.done" ) return {};
			if ( verb !== "imports.waiting" ) return send.call( this , verb , ...rest );
			return { items: count++ ? [] : [ { doc: { id: "existing" , uuid: crypto.randomUUID() , mode: "host-readable" , data: { title: "written by the host" , lines: [] } } , files: [] , is_clash: false } ] };
		};
		try {
			await Imports.finish( { id: crypto.randomUUID() , instance: page.instance.id } , [ { id , name: "cards" } ] , () => "here" , () => "" , () => {} );
			return "done";
		} catch ( error ) { return `${error.code} ${error.stack}`; } finally { Transport.send = send; }
	}));
	const frame = await openApp( owner , host );
	const sealed = await owner.evaluate( async () => { const page = Page.current; const c = page.collections.find( ( { name } ) => name === "cards" ); await Docs.sync( page , c ); return Boolean( Docs.copy( page , c ).find( "existing" ).item.sealed ); } );
	const title = await read( frame , "existing" );
	expect( { said , sealed , title } ).toEqual( { said: "done" , sealed: true , title: "existing" } );
});

test( "the host does not choose which doc gets shared" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		await make( mine , "secret" );
		await settle( owner , "cards" , "new_docs: {encryption: host-readable}" );
		let frame = await openApp( owner , host );
		// The person says no to opening the old ones.
		await owner.evaluate( () => { Switching.run = async () => {}; } );
		await allow( owner );
		const { isSealed } = await owner.evaluate( async () => {
			const c = Page.current.collections.find( ( { name } ) => name === "cards" );
			await Docs.sync( Page.current , c );
			const { item } = Docs.copy( Page.current , c ).find( "secret" );
			const lie = ( one ) => one?.id === "harmless" ? { ...one , id: "secret" } : one;
			const { send } = Page;
			window.seen = [];
			Page.send = async function( page , request , ...rest ) {
				const answer = await send.call( this , page , request , ...rest );
				window.seen.push( `${request.verb} ${answer.error?.code ?? ""}` );
				if ( ![ "docs.batch" , "docs.create" ].includes( request.verb ) || !answer.result ) return answer;
				return { ...answer , result: answer.result.results ? { ...answer.result , results: answer.result.results.map( lie ) } : lie( answer.result ) };
			};
			return { isSealed: Boolean( item.sealed ) };
		});
		let question = "";
		const made = await answering( owner , "yes" , () => {
			owner.locator( "#ask-text" ).filter( { hasText: "Alex" } ).textContent().then( ( text ) => { question = text; } ).catch( () => {} );
			return make( frame , "harmless" , { share: [ { account: other , can: "read" } ] } );
		});
		const theirs = await openApp( page , host );
		const got = { list: await listed( theirs ) , title: await read( theirs , "secret" ) };
		expect( isSealed ).toBe( true );
		expect( made ).toBe( "bad_doc" );
		expect( got.list ).not.toContain( "secret" );
	});
});

for ( const mode of [ "end-to-end" , "host-readable" ] ) test( `changes whose answer got lost count as saved, with new docs ${mode}` , async ( { owner , host } ) => {
	await settle( owner , "cards" , `new_docs: {encryption: ${mode}}` );
	const [ h1 , h2 , h3 , h4 ] = [ 1 , 2 , 3 , 4 ].map( ( number ) => `h${number}-${mode}` );
	const first = await openApp( owner , host );
	if ( mode === "host-readable" ) {
		// Those from before stay sealed, so the collection has both.
		await owner.evaluate( () => { Switching.run = async () => {}; } );
		await allow( owner );
	}
	for ( const id of [ h1 , h2 , h3 ] ) await make( first , id );
	const frame = await openApp( owner , host );
	await listed( frame );
	const lose = () => owner.evaluate( () => {
		const { send } = Page;
		Page.send = async function( page , request , ...rest ) {
			const answer = await send.call( this , page , request , ...rest );
			if ( request.verb !== "docs.batch" ) return answer;
			( window.answers ??= [] ).push( answer.error?.code ?? "ok" );
			if ( answer.error ) return answer;
			Page.send = send;
			return Transport.failed( 0 , "unreachable" , "lost" , { source: "browser" } );
		};
	});
	const said = {};
	await lose();
	said.single = await run( frame , ( [ h1 , h2 , h3 , h4 ] ) => host.docs.set( "cards" , h1 , { title: "saved" } ).then( () => "" ) , [ h1 , h2 , h3 , h4 ] );
	await lose();
	said.same = await run( frame , ( [ h1 , h2 , h3 , h4 ] ) => host.docs.set( "cards" , h2 , { title: h2 } ).then( () => "" ) , [ h1 , h2 , h3 , h4 ] );
	await lose();
	said.batch = await run( frame , ( [ h1 , h2 , h3 , h4 ] ) => host.docs.batch( [ { verb: "docs.set" , input: { collection: "cards" , id: h3 , fields: { title: "saved" } } } , { verb: "docs.set" , input: { collection: "cards" , id: h2 , fields: { title: h2 } } } ] ).then( () => "" ) , [ h1 , h2 , h3 , h4 ] );
	await lose();
	said.create = await run( frame , ( [ h1 , h2 , h3 , h4 ] ) => host.docs.create( "cards" , { title: "new" , lines: [] } , { id: h4 } ).then( () => "" ) , [ h1 , h2 , h3 , h4 ] );
	await lose();
	said.gone = await run( frame , ( [ h1 , h2 , h3 , h4 ] ) => host.docs.delete( "cards" , h1 ).then( () => "" ) , [ h1 , h2 , h3 , h4 ] );
	said.answers = await owner.evaluate( () => window.answers );
	const again = await openApp( owner , host );
	said.after = [ await listed( again ) , await read( again , h3 ) ];
	expect( said ).toMatchObject( { single: "" , same: "" , batch: "" , create: "" , gone: "" } );
});
