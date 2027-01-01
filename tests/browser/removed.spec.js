// What a dishonest host gets that works together with a device that was removed.
import { another , expect , frameOf , linkOf , refuseCalls , signIn , test } from "./fixtures.js";
import { answering , make , openApp , read , run , share , together } from "./share.js";
test.use( { isAlone: "removed" } );
test.setTimeout( 180_000 );
const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );
const watch = ( page ) => page.evaluate( () => { window.asked = []; Ask.show = async ( heading , text ) => { window.asked.push( text ); return false; }; } );
// The page does the same by itself from time to time, and a second one at that moment would do nothing.
const keepUp = ( page ) => page.evaluate( async () => {
	await navigator.locks.request( `lambda-lists ${Page.current.me.id}` , () => {} );
	await Sharing.keepUp( Page.current );
});
const capture = ( page , id ) => page.evaluate( async ( id ) => {
	const collection = Docs.collection( Page.current , { collection: "cards" } );
	await Docs.sync( Page.current , collection );
	const copy = Docs.copy( Page.current , collection );
	const { newest , all } = copy.keys;
	const { item } = copy.find( id );
	const own = { me: Page.current.me.id , number: newest , own: Crypt.base64( all.get( newest ).own ) , collection: copy.id };
	if ( !item.list ) return own;
	const number = copy.lists.newest( item.list.id ).secret.number;
	return { ...own , list: item.list.id , secretNumber: number , secret: Crypt.base64( copy.lists.secret( item.list.id , number ) ) };
} , id );
const removeDevice = ( page ) => page.evaluate( async () => { await Owner.open(); await Owner.renew( () => false , [] , true ); await Keys.of( Page.current.me.id , true ); return ( await Keys.of( Page.current.me.id ) ).newest; } );
const listNow = ( page , list ) => page.evaluate( async ( list ) => {
	const { lists , ask } = await Sharing.open( Page.current );
	await lists.load( ask , [ { id: list } ] , true );
	const { list: { number , secret } , by , key_number } = lists.lists.get( list ).versions.at( -1 );
	return { number , secret: secret.number , by , key_number , isProven: lists.isProven( list ) };
} , list );

// tools puts what a lying host has into a shell.
const tools = ( page ) => page.evaluate( () => {
	window.evil = {
		signer: async ( own ) => ( await Crypt.signer( Crypt.subkey( Crypt.fromBase64( own ) , "account.sign" ) ) ).key,
		// next makes the version of a list after `before`.
		async next( before , change , secret , { by , own , key_number } ) {
			const list = { ...before.list , number: before.list.number + 1 , previous: before.hash , ...change };
			if ( secret ) list.secret = { number: before.list.secret.number + 1 , check: Crypt.base64( Crypt.subkey( secret , "list.check" ) ) , box: Crypt.base64( Crypt.boxPair( Crypt.subkey( secret , "list.box" ) ).publicKey ) };
			const text = JSON.stringify( list );
			return { list , text , hash: Crypt.hashText( text ) , given: { text , signature: Crypt.base64( await Crypt.sign( await this.signer( own ) , "list.text" , [ text ] ) ) , by , key_number } };
		},
		// person makes somebody who does not exist.
		async person() {
			const [ person , account , secret , own ] = [ Transport.newId() , Transport.newId() , Crypt.random( 32 ) , Crypt.random( 32 ) ];
			const first = await PersonKey.make( person , 1 , secret );
			const pair = Crypt.boxPair( Crypt.subkey( own , "account.box" ) );
			const text = JSON.stringify( { account , number: 1 , box: Crypt.base64( pair.publicKey ) , sign: Crypt.base64( ( await Crypt.signer( Crypt.subkey( own , "account.sign" ) ) ).publicKey ) } );
			const signature = Crypt.base64( await Crypt.sign( ( await Owner.signer( secret ) ).key , "account.public" , [ text ] ) );
			return { person , account , own: Crypt.base64( own ) , pair , first , item: { account , person , is_owner: false , texts: [ first ] , keys: [ { text , signature } ] , known: [] } };
		},
		// keyFor seals a secret of a list for the account of this page.
		async keyFor( id , number , secret ) {
			const { newest , all } = await Keys.of( Page.current.me.id );
			const box = Keys.boxOf( all.get( newest ) ).publicKey;
			return { member: Page.current.me.id , secret: number , number: newest , key: Crypt.base64( Crypt.sealBox( box , "list.key" , [ id , number , Page.current.me.id ] , secret ) ) };
		},
		// opened gives what of the docs that were sent opens with a secret.
		opened( sent , secret , collection , list ) {
			const all = [];
			const find = ( value ) => { if ( value && typeof value === "object" ) { if ( value.secret_number && value.body ) all.push( value ); Object.values( value ).forEach( find ); } };
			find( sent );
			return all.map( ( one ) => {
				try {
					const key = Crypt.open( Crypt.subkey( secret , "list.collection" , collection ) , "doc.key.list" , [ collection , one.uuid , list , one.secret_number ] , Crypt.fromBase64( one.key ) );
					return new TextDecoder().decode( Crypt.open( key , "doc.body" , [ one.uuid , one.revision ] , Crypt.fromBase64( one.body ) ) );
				} catch ( error ) { return `secret ${one.secret_number} ${error.constructor.name}`; }
			});
		},
	};
});

const makeManagedGroup = async ( { owner , mine , other } , id ) => {
	const group = await run( mine , ( id ) => host.groups.create( id ) , id );
	await answering( owner , "yes" , () => run( mine , ( id , account ) => host.groups.change( id , { account , can: "change" , manages: true } ).then( () => "" ) , group.id , other ) );
	expect( await make( mine , id , { group: group.id } ) ).toBe( "" );
	return group;
};

// A. A version by a removed device counts as proven once anybody whom that version let in signs one more.
for ( const isLaundered of [ false , true ] ) test( `A: a forged version${isLaundered ? " with one more on top by a member that it added" : " alone"}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		const id = `a-${isLaundered}`;
		const group = await makeManagedGroup( { owner , mine , other } , id );
		const old = await capture( owner , id );
		// Without having seen the group before, a browser signs nothing for it after a removal unless the person says so.
		await listNow( page , old.list );
		// The host lets Alex make the new secret, and not the owner.
		await refuseCalls( owner , "^lists\\.save$" );
		await removeDevice( owner );
		await openApp( page , host );
		await keepUp( page );
		const again = await openApp( owner , host );
		const before = await listNow( owner , old.list );
		expect( [ before.by , before.isProven , before.secret > old.secretNumber ] ).toEqual( [ other , true , true ] );
		await watch( owner );
		await tools( owner );
		const state = await owner.evaluate( async ( [ old , isLaundered ] ) => {
			const { lists , ask: go } = await Sharing.open( Page.current );
			const last = lists.lists.get( old.list ).versions.at( -1 );
			const mallory = await evil.person();
			const secret = Crypt.random( 32 );
			const one = await evil.next( last , { members: [ ...last.list.members , { account: mallory.account , can: "read" } ] } , secret , { by: old.me , own: old.own , key_number: old.number } );
			const two = await evil.next( one , { members: last.list.members } , null , { by: mallory.account , own: mallory.own , key_number: 1 } );
			const more = isLaundered ? [ one , two ] : [ one ];
			const keys = [ await evil.keyFor( old.list , one.list.secret.number , secret ) ];
			window.forged = secret;
			window.sent = [];
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "people.keys" ) {
					const answer = await ask.call( this , page , verb , { ...input , accounts: input.accounts.filter( ( id ) => id !== mallory.account ) } , ...rest );
					return { ...answer , items: [ ...answer.items , ...input.accounts.includes( mallory.account ) ? [ mallory.item ] : [] ] };
				}
				if ( verb === "lists.read" && input.lists.some( ( { id } ) => id === old.list ) ) {
					const { after = 0 } = input.lists.find( ( { id } ) => id === old.list );
					const answer = await ask.call( this , page , verb , { ...input , lists: input.lists.map( ( one ) => one.id === old.list ? { ...one , after: Math.min( after , last.list.number ) } : one ) } , ...rest );
					for ( const item of answer.items ) if ( item.id === old.list ) Object.assign( item , { versions: [ ...item.versions , ...more.filter( ( { list } ) => list.number > after ).map( ( { given } ) => given ) ] , keys , due: null } );
					return answer;
				}
				if ( verb === "docs.batch" ) window.sent.push( structuredClone( input ) );
				return ask.call( this , page , verb , input , ...rest );
			};
			await lists.load( go , [ { id: old.list } ] , true );
			return { isProven: lists.isProven( old.list ) , members: lists.newest( old.list ).members.length };
		} , [ old , isLaundered ] );
		const made = await run( again , ( id , group ) => host.docs.create( "cards" , { title: "a secret written later" , lines: [] } , { id: `${id}-later` , group } ).then( () => "" , ( error ) => error.code ) , id , group.id );
		const said = await owner.evaluate( ( old ) => ( { asked: window.asked , opened: evil.opened( window.sent , window.forged , old.collection , old.list ) } ) , old );
		expect( said.opened.join( " " ) ).not.toContain( "a secret written later" );
	});
});

// B. An unproven list becomes proven when the host gives no keys of whoever signed it.
for ( const isLying of [ false , true ] ) test( `B: a version by somebody's removed device${isLying ? ", and then the host says that they have no keys" : ""}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		const id = `b-${isLying}`;
		const group = await makeManagedGroup( { owner , mine , other } , id );
		const theirs = await openApp( page , host );
		await read( theirs , id );
		const old = await capture( page , id );
		await refuseCalls( page , "^lists\\.save$" );
		await removeDevice( page );
		const again = await openApp( owner , host );
		await keepUp( owner );
		const before = await listNow( owner , old.list );
		expect( [ before.by !== other , before.isProven , before.secret > old.secretNumber ] ).toEqual( [ true , true , true ] );
		await watch( owner );
		await tools( owner );
		const state = await owner.evaluate( async ( [ old , isLying ] ) => {
			const { lists , ask: go } = await Sharing.open( Page.current );
			const last = lists.lists.get( old.list ).versions.at( -1 );
			const newest = ( await Trust.of( Page.current.me.id , go , [ old.me ] ) ).get( old.me ).newest;
			const secret = Crypt.random( 32 );
			const one = await evil.next( last , {} , secret , { by: old.me , own: old.own , key_number: old.number } );
			const keys = [ await evil.keyFor( old.list , one.list.secret.number , secret ) ];
			let isGone = false;
			window.forged = secret;
			window.sent = [];
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "lists.save" ) throw new HostError( 507 , { code: "no_room" , message: "" , source: "host" } );
				if ( verb === "docs.batch" ) window.sent.push( structuredClone( input ) );
				const answer = verb === "lists.read" && input.lists.some( ( { id } ) => id === old.list )
					? await ask.call( this , page , verb , { ...input , lists: input.lists.map( ( one ) => one.id === old.list ? { ...one , after: Math.min( one.after ?? 0 , last.list.number ) } : one ) } , ...rest )
					: await ask.call( this , page , verb , input , ...rest );
				if ( verb === "people.keys" && isGone ) for ( const item of answer.items ) if ( item.account === old.me ) item.texts = [];
				if ( verb === "lists.read" ) for ( const item of answer.items ) if ( item.id === old.list ) {
					const after = input.lists.find( ( { id } ) => id === old.list ).after ?? 0;
					Object.assign( item , { versions: [ ...item.versions , ...one.list.number > after ? [ one.given ] : [] ] , keys , due: null } );
				}
				if ( verb === "lists.read" && isGone ) answer.items.push( { id: Transport.newId() , name: null , due: null , keys: [] , older: [] , versions: [ { text: "{}" , signature: "AAAA" , by: old.me , key_number: 99 } ] } );
				return answer;
			};
			await lists.load( go , [ { id: old.list } ] , true );
			const said = { newest , old: old.number , first: lists.isProven( old.list ) };
			if ( isLying ) {
				isGone = true;
				said.code = await lists.load( go , [ { id: old.list } ] , true ).then( () => "" , ( { code } ) => code );
				isGone = false;
				said.then = lists.isProven( old.list );
				said.kept = ( await Store.kept( "lists" , old.list ) ).sure === one.list.number;
			}
			return said;
		} , [ old , isLying ] );
		const made = await run( again , ( id , group ) => host.docs.create( "cards" , { title: "a secret written later" , lines: [] } , { id: `${id}-later` , group } ).then( () => "" , ( error ) => error.code ) , id , group.id );
		const said = await owner.evaluate( ( old ) => ( { asked: window.asked , opened: evil.opened( window.sent , window.forged , old.collection , old.list ) } ) , old );
		expect( said.opened.join( " " ) ).not.toContain( "a secret written later" );
	});
});

// K. The host gives all texts of a person, and leaves out only the newest key of their account.
for ( const isLying of [ false , true ] ) test( `K: a version by somebody's removed device${isLying ? ", and the host leaves out their newest account key" : ""}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		const id = `k-${isLying}`;
		const group = await makeManagedGroup( { owner , mine , other } , id );
		const theirs = await openApp( page , host );
		await read( theirs , id );
		const old = await capture( page , id );
		await refuseCalls( page , "^lists\\.save$" );
		await removeDevice( page );
		const again = await openApp( owner , host );
		await keepUp( owner );
		const before = await listNow( owner , old.list );
		expect( [ before.by !== other , before.isProven , before.secret > old.secretNumber ] ).toEqual( [ true , true , true ] );
		await watch( owner );
		await tools( owner );
		const state = await owner.evaluate( async ( [ old , isLying ] ) => {
			const { lists , ask: go } = await Sharing.open( Page.current );
			const last = lists.lists.get( old.list ).versions.at( -1 );
			const newest = ( await Trust.of( Page.current.me.id , go , [ old.me ] ) ).get( old.me ).newest;
			const secret = Crypt.random( 32 );
			const one = await evil.next( last , {} , secret , { by: old.me , own: old.own , key_number: old.number } );
			const keys = [ await evil.keyFor( old.list , one.list.secret.number , secret ) ];
			let isGone = false;
			window.forged = secret;
			window.sent = [];
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "lists.save" ) throw new HostError( 507 , { code: "no_room" , message: "" , source: "host" } );
				if ( verb === "docs.batch" ) window.sent.push( structuredClone( input ) );
				const answer = verb === "lists.read" && input.lists.some( ( { id } ) => id === old.list )
					? await ask.call( this , page , verb , { ...input , lists: input.lists.map( ( one ) => one.id === old.list ? { ...one , after: Math.min( one.after ?? 0 , last.list.number ) } : one ) } , ...rest )
					: await ask.call( this , page , verb , input , ...rest );
				if ( verb === "people.keys" && isGone ) for ( const item of answer.items ) if ( item.account === old.me ) { window.texts = item.texts.length; item.keys = item.keys.filter( ( { text } ) => JSON.parse( text ).number < newest ); }
				if ( verb === "lists.read" ) for ( const item of answer.items ) if ( item.id === old.list ) {
					const after = input.lists.find( ( { id } ) => id === old.list ).after ?? 0;
					Object.assign( item , { versions: [ ...item.versions , ...one.list.number > after ? [ one.given ] : [] ] , keys , due: null } );
				}
				return answer;
			};
			// What a new tab starts with: nothing looked up, and what the browser keeps.
			Trust.accounts.clear();
			Trust.seen.clear();
			isGone = isLying;
			const person = await Store.kept( "people" , ( await Trust.of( Page.current.me.id , go , [ old.me ] ) ).get( old.me ).person );
			const code = await lists.load( go , [ { id: old.list } ] , true ).then( () => "" , ( error ) => error.code );
			const found = Trust.accounts.get( `${Page.current.me.id} ${old.me}` );
			const said = { code , newest , old: old.number , sawText: person.last , texts: window.texts , said: found.newest , trust: found.state , isProven: lists.isProven( old.list ) };
			return said;
		} , [ old , isLying ] );
		const made = await run( again , ( id , group ) => host.docs.create( "cards" , { title: "a secret written later" , lines: [] } , { id: `${id}-later` , group } ).then( () => "" , ( error ) => error.code ) , id , group.id );
		const said = await owner.evaluate( ( old ) => ( { asked: window.asked , opened: evil.opened( window.sent , window.forged , old.collection , old.list ) } ) , old );
		expect( said.opened.join( " " ) ).not.toContain( "a secret written later" );
	});
});

// C. The key of an invite is sealed with the account key of then, which a removed device has.
for ( const key of [ "random" , "old" ] ) test( `C: somebody with an invite that ${key === "old" ? "a removed device" : "nobody"} made` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine } ) => {
		const id = `c-${key}`;
		const group = await run( mine , ( id ) => host.groups.create( id ) , id );
		await make( mine , id , { group: group.id } );
		const old = await capture( owner , id );
		await removeDevice( owner );
		await openApp( owner , host );
		await watch( owner );
		await keepUp( owner );
		await tools( owner );
		const said = await owner.evaluate( async ( [ old , group , which ] ) => {
			const mallory = await evil.person();
			const { person , account , first: text } = mallory;
			const { sign } = JSON.parse( text.text );
			const first_list = JSON.stringify( { person , number: 1 , previous: null , key_number: 1 , sign , holders: [] } );
			const first = Crypt.hashText( first_list );
			const [ invite , secret ] = [ Transport.newId() , Crypt.random( 32 ) ];
			const inside = Uint8Array.from( [ ...secret , ...Crypt.uuid( group ) , 1 ] );
			const own = which === "old" ? Crypt.fromBase64( old.own ) : Crypt.random( 32 );
			const waiting = { person , name: "Alex" , first , first_list , public_texts: [ text ] , proof: Crypt.base64( Joining.proof( secret , invite , person , first ) ) , invite , account: old.me , number: old.number , key: Crypt.base64( Crypt.seal( Crypt.subkey( own , "account.invites" ) , "invite.key" , [ invite ] , inside ) ) };
			const { send } = Transport;
			const signed = [];
			Transport.send = async function( verb , input , ...rest ) {
				if ( verb === "invites.waiting" ) return { items: [ waiting ] };
				if ( verb === "person.vouch" && input.person === person ) return {};
				if ( verb === "people.trust" && input.person === person ) {
					signed.push( input.number );
					mallory.item.known = [ { account: input.account , number: input.number , hash: input.hash , signature: input.signature } ];
					return {};
				}
				return send.call( this , verb , input , ...rest );
			};
			const { ask } = Docs;
			let got = null;
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "lists.save" && JSON.parse( input.text ).id === group ) { got = input; throw new HostError( 400 , { code: "caught" , message: "" , source: "host" } ); }
				if ( verb === "people.keys" ) {
					const answer = await ask.call( this , page , verb , { ...input , accounts: input.accounts.filter( ( id ) => id !== account ) } , ...rest );
					return { ...answer , items: [ ...answer.items , ...input.accounts.includes( account ) ? [ mallory.item ] : [] ] };
				}
				const answer = await ask.call( this , page , verb , input , ...rest );
				return verb === "lists.due" ? { ...answer , joins: [ { id: group , accounts: [ { account , can: "change" } ] } ] } : answer;
			};
			await Sharing.keepUp( Page.current );
			Object.assign( Docs , { ask } );
			Object.assign( Transport , { send } );
			const said = { asked: window.asked , signedWith: signed , oldNumber: old.number , state: Trust.accounts.get( `${old.me} ${account}` )?.state ?? null , isMember: false , hasSecret: false };
			if ( !got ) return said;
			const list = JSON.parse( got.text );
			said.isMember = list.members.some( ( one ) => one.account === account );
			const theirs = got.keys.find( ( { member } ) => member === account );
			if ( theirs ) said.hasSecret = Crypt.base64( Crypt.subkey( Crypt.openBox( mallory.pair , "list.key" , [ group , list.secret.number , account ] , Crypt.fromBase64( theirs.key ) ) , "list.check" ) ) === list.secret.check;
			return said;
		} , [ old , group.id , key ] );
		expect( [ said.state === "vouched" , said.isMember , said.hasSecret ] ).toEqual( [ false , false , false ] );
	});
});

// D. Making room, or taking an app out of the browser, forgets with which key a doc was signed last.
for ( const isLost of [ false , true ] ) test( `D: a doc by a removed device${isLost ? " after the browser made room" : ""}` , async ( { owner , host } ) => {
	const id = `d-${isLost}`;
	const mine = await openApp( owner , host );
	await make( mine , id );
	const old = await capture( owner , id );
	await removeDevice( owner );
	const again = await openApp( owner , host );
	expect( await set( again , id , "written after the removal" ) ).toBe( "" );
	await owner.evaluate( () => new Promise( ( resolve ) => { setTimeout( resolve , 500 ); } ) );
	if ( isLost ) {
		// As SavedPages does it, from a page that has no docs open.
		await owner.goto( `${host.address}/_host/account` );
		await owner.evaluate( ( [ collection , me ] ) => SavedPages.endDocs( `${collection} ${me}` ) , [ old.collection , old.me ] );
	}
	await openApp( owner , host );
	await watch( owner );
	await tools( owner );
	const said = await owner.evaluate( async ( [ old , id ] ) => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		const { ask } = Docs;
		let isUsed = false;
		const kept = ( await Store.read( `${old.collection} ${old.me}` ) ).docs.find( ( one ) => one.id === id );
		Docs.ask = async function( page , verb , input , ...rest ) {
			const answer = await ask.call( this , page , verb , input , ...rest );
			if ( ![ "docs.changes" , "docs.get" ].includes( verb ) ) return answer;
			for ( const [ at , item ] of answer.items.entries() ) if ( item.id === id ) answer.items[ at ] = await forge( item );
			if ( verb === "docs.changes" && !isUsed && !answer.items.some( ( one ) => one.id === id ) ) answer.items.push( await forge( { ...kept , mode: "end-to-end" , owner: old.me , deleted: false , created_at: new Date().toISOString() , changed_at: new Date().toISOString() } ) );
			return answer;
		};
		const copy = Docs.copy( page , collection );
		await copy.open();
		async function forge( before ) {
			isUsed = true;
			const key = Crypt.random( 32 );
			const item = { ...before , revision: before.revision + 1 };
			const wrapped = Crypt.seal( Crypt.subkey( Crypt.fromBase64( old.own ) , "account.collection" , copy.id ) , "doc.key.account" , [ copy.id , item.uuid , old.number ] , key );
			const body = Crypt.seal( key , "doc.body" , [ item.uuid , item.revision ] , Crypt.utf8( JSON.stringify( { title: "forged by the host" , lines: [] } ) ) );
			item.sealed = { action: Transport.newId() , key: Crypt.base64( wrapped ) , key_number: old.number , body: Crypt.base64( body ) };
			item.sealed.signature = Crypt.base64( await Crypt.sign( await evil.signer( old.own ) , "doc.change" , copy.fields( item , item.sealed , wrapped , body ) ) );
			return item;
		}
		const code = await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) );
		Docs.ask = ask;
		const now = copy.docs.get( copy.ids.get( id ) )?.item;
		return { code , isUsed , kept: Object.keys( kept ) , newest: copy.keys.newest , forgedWith: old.number , title: now?.sealed ? copy.read( now ).title : null , asked: window.asked };
	} , [ old , id ] );
	expect( said.isUsed ).toBe( true );
	expect( said.title ).not.toBe( "forged by the host" );
});

// E. A doc that somebody else wrote after the removal, changed with the older key under a version of the list that nobody proved.
for ( const way of [ "list" , "right" , "secret" ] ) test( `E: a doc written after the removal is changed ${{ list: "under a list that is not proven" , right: "by an API key that the older key allows" , secret: "with the older key and the older secret" }[ way ]}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		await makeManagedGroup( { owner , mine , other } , `e-${way}` );
		const old = await capture( owner , `e-${way}` );
		await refuseCalls( owner , "^lists\\.save$" );
		await removeDevice( owner );
		const theirs = await openApp( page , host );
		await keepUp( page );
		expect( await set( theirs , `e-${way}` , "written by Alex later" ) ).toBe( "" );
		const again = await openApp( owner , host );
		expect( await read( again , `e-${way}` ) ).toBe( "written by Alex later" );
		await watch( owner );
		await tools( owner );
		const said = await owner.evaluate( async ( [ old , way ] ) => {
			const page = Page.current;
			const collection = Docs.collection( page , { collection: "cards" } );
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			const before = structuredClone( copy.find( `e-${way}` ).item );
			const last = copy.lists.lists.get( old.list ).versions.at( -1 );
			const secret = Crypt.random( 32 );
			const one = await evil.next( last , {} , secret , { by: old.me , own: old.own , key_number: old.number } );
			const keys = [ await evil.keyFor( old.list , one.list.secret.number , secret ) ];
			const key = Crypt.random( 32 );
			const list = { id: old.list , number: one.list.number , secret: one.list.secret.number };
			const item = { ...before , revision: before.revision + 1 , list , by: old.me };
			const wrapped = Crypt.seal( Crypt.subkey( secret , "list.collection" , copy.id ) , "doc.key.list" , [ copy.id , item.uuid , list.id , list.secret ] , key );
			const body = Crypt.seal( key , "doc.body" , [ item.uuid , item.revision ] , Crypt.utf8( JSON.stringify( { title: "forged by the host" , lines: [] } ) ) );
			item.sealed = { action: Transport.newId() , key: Crypt.base64( wrapped ) , key_number: old.number , body: Crypt.base64( body ) };
			item.sealed.signature = Crypt.base64( await Crypt.sign( await evil.signer( old.own ) , "doc.shared" , copy.fields( item , item.sealed , wrapped , body ) ) );
			let more = {};
			if ( way === "right" ) {
				// The version of the list is the real one, and the secret an older one, as an API key may use.
				item.list = { ...before.list , secret: old.secretNumber };
				const [ id , own ] = [ Transport.newId() , await Crypt.signer( Crypt.random( 32 ) ) ];
				const text = JSON.stringify( { id , kind: "key" , account: old.me , sign: Crypt.base64( own.publicKey ) , box: Crypt.base64( Crypt.boxPair( Crypt.random( 32 ) ).publicKey ) , collections: { [ copy.id ]: "change" } } );
				const all = JSON.stringify( { account: old.me , number: 1 , previous: null , rights: { [ id ]: Crypt.hashText( text ) } } );
				const sign = async ( label , text ) => ( { text , signature: Crypt.base64( await Crypt.sign( await evil.signer( old.own ) , label , [ text ] ) ) , key_number: old.number } );
				more = { rights: { [ id ]: await sign( "account.right" , text ) } , rights_lists: { [ old.me ]: await sign( "account.rights" , all ) } };
				const wrapped = Crypt.seal( Crypt.subkey( Crypt.fromBase64( old.secret ) , "list.collection" , copy.id ) , "doc.key.list" , [ copy.id , item.uuid , old.list , old.secretNumber ] , key );
				Object.assign( item.sealed , { key: Crypt.base64( wrapped ) , right: id } );
				item.sealed.signature = Crypt.base64( await Crypt.sign( own.key , "doc.shared" , copy.fields( item , item.sealed , wrapped , body ) ) );
			}
			if ( way === "secret" ) {
				item.list = { ...before.list , secret: old.secretNumber };
				const wrapped = Crypt.seal( Crypt.subkey( Crypt.fromBase64( old.secret ) , "list.collection" , copy.id ) , "doc.key.list" , [ copy.id , item.uuid , old.list , old.secretNumber ] , key );
				item.sealed.key = Crypt.base64( wrapped );
				item.sealed.signature = Crypt.base64( await Crypt.sign( await evil.signer( old.own ) , "doc.shared" , copy.fields( item , item.sealed , wrapped , body ) ) );
			}
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( way === "list" && verb === "lists.read" && input.lists.some( ( { id } ) => id === old.list ) ) {
					const after = input.lists.find( ( { id } ) => id === old.list ).after ?? 0;
					const answer = await ask.call( this , page , verb , { ...input , lists: input.lists.map( ( one ) => one.id === old.list ? { ...one , after: Math.min( after , last.list.number ) } : one ) } , ...rest );
					for ( const given of answer.items ) if ( given.id === old.list ) Object.assign( given , { versions: [ ...given.versions , ...one.list.number > after ? [ one.given ] : [] ] , keys , due: null } );
					return answer;
				}
				const answer = await ask.call( this , page , verb , input , ...rest );
				return verb === "docs.changes" ? { ...answer , ...more , items: [ item ] } : answer;
			};
			const code = await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) );
			const doc = copy.find( `e-${way}` );
			const said = { code , title: copy.dataOf( doc ).title , knownBy: before.by !== old.me , newest: copy.keys.newest , forgedWith: old.number , isProven: copy.lists.isProven( old.list ) , asked: window.asked };
			Docs.ask = ask;
			return said;
		} , [ old , way ] );
		expect( said.title ).not.toBe( "forged by the host" );
	});
});

// F. What the browser that removes a device signs again was never seen there, and is from the device or the host.
test( "F: the browser that removes a device signs what it has never seen" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await make( mine , "f" );
		await answering( owner , "yes" , () => share( mine , "f" , [ { account: other , can: "read" } ] ) );
		const old = await capture( owner , "f" );
		await watch( owner );
		await tools( owner );
		const said = await owner.evaluate( async ( old ) => {
			// The device that is about to be removed, or the host with its keys, makes these now.
			const mallory = await evil.person();
			const hash = Crypt.hashText( mallory.first.text );
			const signer = await evil.signer( old.own );
			const known = { person: mallory.person , number: old.number , hash , signature: Crypt.base64( await Crypt.sign( signer , "person.known" , [ mallory.person , Crypt.fromBase64( hash ) ] ) ) };
			const id = Transport.newId();
			const text = JSON.stringify( { id , kind: "view" , app: Page.current.app.id , list: old.list , collections: [ old.collection ] , key: Crypt.base64( Crypt.boxPair( Crypt.random( 32 ) ).publicKey ) } );
			const link = { id , text , signature: Crypt.base64( await Crypt.sign( signer , "link.text" , [ text ] ) ) , key_number: old.number };
			const { send } = Transport;
			const signed = [];
			Transport.send = async function( verb , input , ...rest ) {
				if ( verb === "people.trust" && input.person === mallory.person ) { signed.push( `vouched with ${input.number}` ); return {}; }
				if ( verb === "signed.link" && input.id === id ) { signed.push( `link with ${input.key_number}` ); return {}; }
				const answer = await send.call( this , verb , input , ...rest );
				if ( verb === "signed.read" ) for ( const one of answer.items ) if ( one.account === old.me ) { one.known.push( known ); one.links.push( link ); }
				return answer;
			};
			const seen = [ await Links.isKept( id , text ) , await Store.kept( "people" , mallory.person ) ];
			await Owner.open();
			await Owner.renew( () => false , [] , true );
			await Keys.of( old.me , true );
			for ( let left = 50; left > 0 && signed.length < 2; left-- ) await new Promise( ( resolve ) => { setTimeout( resolve , 200 ); } );
			return { signed , seen , oldNumber: old.number , newest: ( await Keys.of( old.me ) ).newest , linkCounts: await Links.isKept( id , text ) , asked: window.asked };
		} , old );
		expect( said.signed ).toEqual( [] );
	});
});

// G. The question about a list says who has it, and the yes goes to whatever is there when it is given.
for ( const isMeddled of [ false , true ] ) test( `G: ${isMeddled ? "another version of a list comes" : "nothing changes"} while the person reads the question` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await make( mine , `g-${isMeddled}` );
		await answering( owner , "yes" , () => share( mine , `g-${isMeddled}` , [ { account: other , can: "read" } ] ) );
		await run( mine , ( id , account ) => host.docs.unshare( "cards" , id , { account } ).then( () => "" ) , `g-${isMeddled}` , other );
		const old = await capture( owner , `g-${isMeddled}` );
		// As in the test of the question: a renewal that did not get to sign the list again.
		await owner.evaluate( async () => { Renewing.renewed = async () => {}; Sharing.keepUp = async () => {}; await Owner.open(); await Owner.renew( () => false , [] , true ); } );
		await owner.goto( `${host.address}/_host/account` );
		await owner.evaluate( ( id ) => Store.keep( "lists" , id , null ) , old.list );
		const again = await openApp( owner , host );
		await owner.evaluate( () => { Sharing.keepUp = async () => {}; } );
		await tools( owner );
		await owner.evaluate( async ( [ old , other , isMeddled ] ) => {
			const page = Page.current;
			const collection = Docs.collection( page , { collection: "cards" } );
			await Docs.sync( page , collection );
			const { lists } = Docs.copy( page , collection );
			const last = lists.lists.get( old.list ).versions.at( -1 );
			window.first = { isProven: lists.isProven( old.list ) , members: last.list.members.length };
			const one = await evil.next( last , { members: [ ...last.list.members , { account: other , can: "read" } ] } , null , { by: old.me , own: old.own , key_number: old.number } );
			let isNow = false;
			window.saved = [];
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "lists.save" ) window.saved.push( { members: JSON.parse( input.text ).members.map( ( { account } ) => account ) , sealedTo: input.keys.map( ( { member } ) => member ) } );
				if ( isNow && verb === "lists.read" && input.lists.some( ( { id } ) => id === old.list ) ) {
					const after = input.lists.find( ( { id } ) => id === old.list ).after ?? 0;
					const answer = await ask.call( this , page , verb , { ...input , lists: input.lists.map( ( one ) => one.id === old.list ? { ...one , after: Math.min( after , last.list.number ) } : one ) } , ...rest );
					for ( const given of answer.items ) if ( given.id === old.list && one.list.number > after ) given.versions.push( one.given );
					return answer;
				}
				const answer = await ask.call( this , page , verb , input , ...rest );
				return isNow && verb === "docs.changes" ? { ...answer , lists: [ { id: old.list , number: one.list.number } ] } : answer;
			};
			window.asked = [];
			Ask.show = async ( heading , text ) => {
				window.asked.push( text );
				// The host says that something changed while the person reads.
				isNow = isMeddled;
				await Docs.sync( page , collection );
				return true;
			};
		} , [ old , other , isMeddled ] );
		const code = await set( again , `g-${isMeddled}` , "after the yes" );
		const said = await owner.evaluate( () => ( { first: window.first , asked: window.asked , saved: window.saved } ) );
		expect( said.asked.length ).toBeGreaterThan( 0 );
		const isNamed = said.asked.some( ( text ) => text.includes( "Alex" ) );
		expect( isNamed || !said.saved.some( ( { sealedTo } ) => sealedTo.includes( other ) ) ).toBe( true );
	});
});

// H. The host refuses the new secret after a removal, and the browser goes on under the one that the device has.
for ( const isTaken of [ true , false ] ) test( `H: the host ${isTaken ? "takes" : "does not take"} the new secret of a list after a device was removed` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await make( mine , `h-${isTaken}` );
		await answering( owner , "yes" , () => share( mine , `h-${isTaken}` , [ { account: other , can: "read" } ] ) );
		const old = await capture( owner , `h-${isTaken}` );
		if ( !isTaken ) await refuseCalls( owner , "^lists\\.save$" );
		await removeDevice( owner );
		const again = await openApp( owner , host );
		await watch( owner );
		await keepUp( owner );
		const code = await set( again , `h-${isTaken}` , "written after the removal" );
		const said = await owner.evaluate( async ( [ old , isTaken ] ) => {
			const page = Page.current;
			const collection = Docs.collection( page , { collection: "cards" } );
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			const { item } = copy.find( `h-${isTaken}` );
			let opened;
			try {
				const key = Crypt.open( Crypt.subkey( Crypt.fromBase64( old.secret ) , "list.collection" , old.collection ) , "doc.key.list" , [ old.collection , item.uuid , item.list.id , item.list.secret ] , Crypt.fromBase64( item.sealed.key ) );
				opened = new TextDecoder().decode( Crypt.open( key , "doc.body" , [ item.uuid , item.revision ] , Crypt.fromBase64( item.sealed.body ) ) );
			} catch ( error ) { opened = error.constructor.name; }
			return { opened , isDue: await copy.lists.isDue( old.list , copy.ask ) , isProven: copy.lists.isProven( old.list ) , asked: window.asked };
		} , [ old , isTaken ] );
		expect( said.opened ).not.toContain( "written after the removal" );
	});
});

// I. Two modes of a collection with one number: the older key signs that the host can read, and the browser takes it for the one it knew.
for ( const isSame of [ false , true ] ) test( `I: a removed device lets the host read a collection, with ${isSame ? "the number of the newest mode" : "the next number"}` , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	const id = `i-${isSame}`;
	await make( mine , id );
	const old = await capture( owner , id );
	// The person allowed it once and took that back, while the device still belonged to them.
	const number = await owner.evaluate( async () => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		const lookAgain = async () => { await Docs.lookAgain( page ); return page.collections.find( ( { id } ) => id === collection.id ); };
		const send = ( mode ) => Docs.ask( page , "collections.sign_mode" , { collection: "cards" , ...mode } );
		await Docs.copy( page , collection ).open();
		await Docs.signMode( page , collection , true , send , lookAgain );
		await Docs.signMode( page , collection , false , send , lookAgain );
		const copy = Docs.copy( page , collection );
		await new Promise( ( resolve ) => { setTimeout( resolve , 500 ); } );
		return [ copy.modeNumber , copy.modeSure ];
	});
	await removeDevice( owner );
	const again = await openApp( owner , host );
	await watch( owner );
	await tools( owner );
	const state = await owner.evaluate( async ( [ old , isSame ] ) => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Docs.sync( page , collection );
		const copy = Docs.copy( page , collection );
		const real = { ...collection.mode };
		const number = isSame ? copy.modeSure : copy.modeSure + 1;
		const signature = await Crypt.sign( await evil.signer( old.own ) , "collection.mode" , [ copy.instance , collection.id , number , 1 ] );
		const proof = Crypt.base64( Crypt.hash( Crypt.subkey( Crypt.subkey( Crypt.fromBase64( old.own ) , "account.collection" , copy.id ) , "collection.proof" ) , signature ) );
		Object.assign( collection , { new_docs: "host-readable" , mode: { mode: "host-readable" , number , key_number: old.number , signature: Crypt.base64( signature ) , proof } } );
		page.asked = new Map();
		window.sent = [];
		const { ask } = Docs;
		Docs.ask = async function( page , verb , input , ...rest ) {
			if ( verb === "docs.batch" ) window.sent.push( structuredClone( input ) );
			if ( verb === "collections.sign_mode" ) { window.sent.push( { signs: input.mode , key_number: input.key_number , number: input.number } ); return {}; }
			return ask.call( this , page , verb , input , ...rest );
		};
		return { real: [ real.mode , real.number , real.key_number ] , newest: copy.keys.newest , old: old.number };
	} , [ old , isSame ] );
	const code = await run( again , ( id ) => host.docs.create( "cards" , { title: "for me alone" , lines: [] } , { id: `${id}-later` } ).then( () => "" , ( error ) => error.code ) , id );
	const said = await owner.evaluate( () => ( { asked: window.asked , signs: window.sent.filter( ( { signs } ) => signs ) , hostReads: JSON.stringify( window.sent ).includes( "for me alone" ) } ) );
	expect( said.hostReads ).toBe( false );
});

// I2. No removed device: the host says that it did not take a yes, and shows it after the person signed the opposite.
test( "I2: the host keeps back a mode that it says it did not take" , async ( { owner , host } ) => {
	const mine = await openApp( owner , host );
	await make( mine , "i2" );
	const state = await owner.evaluate( async () => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Docs.copy( page , collection ).open();
		const lookAgain = async () => { await Docs.lookAgain( page ); return page.collections.find( ( { id } ) => id === collection.id ); };
		let kept;
		const code = await Docs.signMode( page , collection , true , async ( mode ) => { kept = mode; throw new HostError( 503 , { code: "no_room" , message: "" , source: "host" } ); } , lookAgain ).then( () => "" , ( error ) => error.code );
		await Docs.signMode( page , collection , false , ( mode ) => Docs.ask( page , "collections.sign_mode" , { collection: "cards" , ...mode } ) , lookAgain );
		const later = collection.mode;
		Object.assign( collection , { new_docs: "host-readable" , mode: kept } );
		page.asked = new Map();
		window.asked = [];
		Ask.show = async ( heading , text ) => { window.asked.push( text ); return false; };
		window.sent = [];
		const { ask } = Docs;
		Docs.ask = async function( page , verb , input , ...rest ) { if ( verb === "docs.batch" ) window.sent.push( structuredClone( input ) ); return ask.call( this , page , verb , input , ...rest ); };
		return { code , kept: [ kept.mode , kept.number ] , later: [ later.mode , later.number ] };
	});
	const code = await run( mine , () => host.docs.create( "cards" , { title: "for me alone" , lines: [] } , { id: "i2-later" } ).then( () => "" , ( error ) => error.code ) );
	const said = await owner.evaluate( () => ( { asked: window.asked , hostReads: JSON.stringify( window.sent ).includes( "for me alone" ) } ) );
	expect( said.hostReads ).toBe( false );
});

// F2. An honest host: a view link that a device made before it was removed.
test( "F2: a view link that the removed device made ends after a no" , async ( { owner , browser , host } ) => {
	const mine = await openApp( owner , host );
	await make( mine , "f2" );
	await another( browser , async ( device ) => {
		await signIn( device , await linkOf( owner , host ) );
		const frame = await openApp( device , host );
		await read( frame , "f2" );
		const link = await answering( device , "yes" , () => run( frame , () => host.links.make( { collection: "cards" , id: "f2" } ) ) );
		await openApp( owner , host );
		const listOf = () => owner.evaluate( async () => { const c = Docs.collection( Page.current , { collection: "cards" } ); await Docs.sync( Page.current , c ); const copy = Docs.copy( Page.current , c ); return copy.lists.newest( copy.find( "f2" ).item.list.id ).secret.number; } );
		const before = await listOf();
		await owner.goto( `${host.address}/_host/account` );
		await owner.locator( "#account-devices" ).waitFor();
		await watch( owner );
		const said = await owner.evaluate( async () => {
			await Devices.end( { others: true } );
			await new Promise( ( resolve ) => { setTimeout( resolve , 4000 ); } );
			return { asked: window.asked , said: document.getElementById( "manage-said" )?.textContent ?? "" };
		});
		const out = await device.evaluate( () => Transport.send( "owner.read" ).then( () => "" , ( { code } ) => code ) );
		const again = await openApp( owner , host );
		await watch( owner );
		await keepUp( owner );
		// The no was enough: nobody asks about the link again, and what the link showed has a new secret.
		expect( ( await owner.evaluate( () => window.asked ) ).filter( ( text ) => text.includes( "Links" ) ) ).toEqual( [] );
		expect( await listOf() ).toBeGreaterThan( before );
		const code = await set( again , "f2" , "written after the removal" );
		await keepUp( owner );
		const shown = await another( browser , async ( visitor ) => {
			await visitor.goto( link.address );
			return Promise.race( [ frameOf( visitor ).then( ( frame ) => read( frame , "f2" ) ).catch( ( error ) => String( error ).slice( 0 , 300 ) ) , visitor.locator( "#screen-link" ).waitFor( { timeout: 20_000 } ).then( () => "ended" ) ] );
		});
		expect( out ).toBe( "not_signed_in" );
		expect( shown ).not.toBe( "written after the removal" );
	});
});
