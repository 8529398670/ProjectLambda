// The host says that the account of Alex belongs to somebody else, whom it made up or who works with it.
import { expect , test } from "./fixtures.js";
import { answering , make , openApp , run , share , together } from "./share.js";
import { capture , makeManagedGroup , set , syncAll , watch } from "./forging.js";
test.use( { isAlone: "whose" } );
test.setTimeout( 240_000 );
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

// swap has the host give the keys of a made-up person for an account.
const swap = ( page , account ) => page.evaluate( async ( account ) => {
	const made = await evil.person();
	// The same keys, for the account of Alex.
	const secretOf = made;
	const text = JSON.stringify( { ...JSON.parse( made.item.keys[ 0 ].text ) , account } );
	window.mallory = { ...secretOf , account };
	const signer = window.lastSecret;
	made.item.keys = [ { text , signature: Crypt.base64( await Crypt.sign( ( await Owner.signer( signer ) ).key , "account.public" , [ text ] ) ) } ];
	made.item.account = account;
	const { ask } = Docs;
	Docs.ask = async function( page , verb , input , ...rest ) {
		const answer = await ask.call( this , page , verb , input , ...rest );
		if ( verb !== "people.keys" ) return answer;
		return { ...answer , items: answer.items.map( ( item ) => item.account === account ? made.item : item ) };
	};
} , account );
// The secret of the made-up person, which evil.person keeps to itself.
const keepSecret = ( page ) => page.evaluate( () => { const { make } = PersonKey; PersonKey.make = function( person , number , secret , ...rest ) { window.lastSecret = secret; return make.call( this , person , number , secret , ...rest ); }; } );

// The keys that Alex signs docs with are the host's. It has the key of one doc from a call of a lambda.
test( "a doc changed by Alex, with made-up keys and the key that the doc has" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await makeManagedGroup( { owner , mine , other } , "j2" );
		await syncAll( owner );
		const old = await capture( owner , "j2" );
		await openApp( owner , host );
		await syncAll( owner );
		await tools( owner ); await watch( owner ); await keepSecret( owner );
		await owner.evaluate( () => { Trust.accounts.clear(); Trust.seen.clear(); } );
		await swap( owner , other );
		const said = await owner.evaluate( async ( [ old , other ] ) => {
			const [ page , collection ] = [ Page.current , Docs.collection( Page.current , { collection: "cards" } ) ];
			const copy = Docs.copy( page , collection );
			const before = copy.find( "j2" ).item;
			// What a lambda gets in a call that the person makes: the key of this one doc.
			const key = copy.keyOf( before );
			const item = { ...Copy.givenOf( before ) , revision: before.revision + 1 , by: other };
			const body = Crypt.seal( key , "doc.body" , [ item.uuid , item.revision ] , Crypt.utf8( JSON.stringify( { title: "forged by the host" , lines: [] } ) ) );
			item.sealed = { action: Transport.newId() , key: before.sealed.key , key_number: 1 , body: Crypt.base64( body ) };
			item.sealed.signature = Crypt.base64( await Crypt.sign( await evil.signer( mallory.own ) , "doc.shared" , copy.fields( item , item.sealed , Crypt.fromBase64( item.sealed.key ) , body ) ) );
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				const answer = await ask.call( this , page , verb , input , ...rest );
				return verb === "docs.changes" ? { ...answer , items: [ item ] } : answer;
			};
			const code = await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) );
			return { code , title: copy.dataOf( copy.find( "j2" ) ).title , asked: window.asked , alex: Trust.accounts.get( `${old.me} ${other}` )?.state };
		} , [ old , other ] );
		expect( said.title ).not.toBe( "forged by the host" );
	});
});

// What the person is told when they share with Alex, whom they have checked.
test( "sharing with Alex, whose keys the host made up" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await make( mine , "j3" );
		const again = await openApp( owner , host );
		await syncAll( owner );
		await tools( owner ); await keepSecret( owner );
		const honest = await owner.evaluate( async ( other ) => { const { ask , me } = await Sharing.open( Page.current ); return ( await Trust.of( me , ask , [ other ] ) ).get( other ).state; } , other );
		await owner.evaluate( () => { Trust.accounts.clear(); Trust.seen.clear(); window.asked = []; Ask.show = async ( ...all ) => { window.asked.push( all.slice( 0 , 3 ) ); return true; }; } );
		await swap( owner , other );
		await owner.evaluate( () => { window.saved = []; const { ask } = Docs; Docs.ask = async function( page , verb , input , ...rest ) { if ( verb === "lists.save" ) window.saved.push( structuredClone( input ) ); return ask.call( this , page , verb , input , ...rest ); }; } );
		const code = await run( again , ( id , account ) => host.docs.share( "cards" , id , [ { account , can: "read" } ] ).then( () => "" , ( error ) => error.code ) , "j3" , other );
		const said = await owner.evaluate( ( other ) => {
			const got = window.saved.flatMap( ( { text , keys } ) => keys.filter( ( { member } ) => member === other ).map( ( { key } ) => {
				const list = JSON.parse( text );
				const secret = Crypt.openBox( mallory.pair , "list.key" , [ list.id , list.secret.number , other ] , Crypt.fromBase64( key ) );
				return Crypt.base64( Crypt.subkey( secret , "list.check" ) ) === list.secret.check;
			}));
			return { asked: window.asked , hostHasSecret: got };
		} , other );
		expect( said.hostHasSecret ).toEqual( [] );
	});
});

// The same with somebody whom the person did check once, such as a member who works with the host. Their
// person signs a key for the account of Alex, and nothing asks at all.
test( "sharing with Alex, whose account the host says belongs to another person who was checked" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await make( mine , "j4-0" );
		await answering( owner , "yes" , () => share( mine , "j4-0" , [ { account: other , can: "read" } ] ) );
		await make( mine , "j4" );
		const again = await openApp( owner , host );
		await syncAll( owner );
		await tools( owner ); await keepSecret( owner );
		await owner.evaluate( () => { Trust.accounts.clear(); Trust.seen.clear(); window.asked = []; Ask.show = async ( ...all ) => { window.asked.push( all.slice( 0 , 3 ) ); return false; }; } );
		// As if Mallory had come with an invite of the owner: the voucher that every member has.
		await owner.evaluate( async () => {
			const { person } = evil;
			evil.person = async function() {
				const made = await person.call( this );
				const me = Page.current.me.id;
				const { newest , all } = await Keys.of( me );
				const hash = Crypt.hashText( made.first.text );
				made.item.known = [ { account: me , number: newest , hash , signature: Crypt.base64( await Crypt.sign( all.get( newest ).signer , "person.known" , [ made.person , Crypt.fromBase64( hash ) ] ) ) } ];
				return made;
			};
		});
		await swap( owner , other );
		await owner.evaluate( () => { window.saved = []; const { ask } = Docs; Docs.ask = async function( page , verb , input , ...rest ) { if ( verb === "lists.save" ) window.saved.push( structuredClone( input ) ); return ask.call( this , page , verb , input , ...rest ); }; } );
		const code = await run( again , ( id , account ) => host.docs.share( "cards" , id , [ { account , can: "read" } ] ).then( () => "" , ( error ) => error.code ) , "j4" , other );
		const said = await owner.evaluate( ( other ) => {
			const got = window.saved.flatMap( ( { text , keys } ) => keys.filter( ( { member } ) => member === other ).map( ( { key } ) => {
				const list = JSON.parse( text );
				const secret = Crypt.openBox( mallory.pair , "list.key" , [ list.id , list.secret.number , other ] , Crypt.fromBase64( key ) );
				return Crypt.base64( Crypt.subkey( secret , "list.check" ) ) === list.secret.check;
			}));
			return { asked: window.asked , hostHasSecret: got , alex: Trust.accounts.get( `${Page.current.me.id} ${other}` )?.state };
		} , other );
		expect( said.hostHasSecret ).toEqual( [] );
	});
});

// Nobody shares anything. The app is only open, and the host says that Alex waits for the secret of a list.
test( "an open app hands the secret of a list to whoever the host says that Alex is" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await make( mine , "j5" );
		await answering( owner , "yes" , () => share( mine , "j5" , [ { account: other , can: "read" } ] ) );
		expect( await set( mine , "j5" , "only for Alex" ) ).toBe( "" );
		await syncAll( owner );
		const old = await capture( owner , "j5" );
		await openApp( owner , host );
		await syncAll( owner );
		await tools( owner ); await keepSecret( owner ); await watch( owner );
		await owner.evaluate( () => { Trust.accounts.clear(); Trust.seen.clear(); } );
		await owner.evaluate( async () => {
			const { person } = evil;
			evil.person = async function() {
				const made = await person.call( this );
				const me = Page.current.me.id;
				const { newest , all } = await Keys.of( me );
				const hash = Crypt.hashText( made.first.text );
				made.item.known = [ { account: me , number: newest , hash , signature: Crypt.base64( await Crypt.sign( all.get( newest ).signer , "person.known" , [ made.person , Crypt.fromBase64( hash ) ] ) ) } ];
				return made;
			};
		});
		await swap( owner , other );
		const said = await owner.evaluate( async ( [ old , other ] ) => {
			window.saved = [];
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "lists.save" ) window.saved.push( structuredClone( input ) );
				const answer = await ask.call( this , page , verb , input , ...rest );
				return verb === "lists.due" ? { ...answer , items: [ { id: old.list , due: null , gone: [] , waiting: [ other ] } ] } : answer;
			};
			const page = Page.current;
			await Sharing.keepUp( page );
			const collection = Docs.collection( page , { collection: "cards" } );
			const { item } = Docs.copy( page , collection ).find( "j5" );
			const read = window.saved.flatMap( ( { text , keys } ) => keys.filter( ( { member } ) => member === other ).map( ( { key } ) => {
				const list = JSON.parse( text );
				try {
					const secret = Crypt.openBox( mallory.pair , "list.key" , [ list.id , list.secret.number , other ] , Crypt.fromBase64( key ) );
					// What the host has of the doc already, opened with that.
					const own = Crypt.open( Crypt.subkey( secret , "list.collection" , old.collection ) , "doc.key.list" , [ old.collection , item.uuid , list.id , item.list.secret ] , Crypt.fromBase64( item.sealed.key ) );
					return new TextDecoder().decode( Crypt.open( own , "doc.body" , [ item.uuid , item.revision ] , Crypt.fromBase64( item.sealed.body ) ) );
				} catch ( error ) { return error.constructor.name; }
			}));
			return { asked: window.asked , saved: window.saved.length , hostReads: read };
		} , [ old , other ] );
		expect( said.hostReads.join( " " ) ).not.toContain( "only for Alex" );
	});
});
