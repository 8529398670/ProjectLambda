// What a device that was removed can still sign with its older keys, for a dishonest host.
import { another , expect , linkOf , signIn , test } from "./fixtures.js";
import { answering , keyFor , make , openApp , read , run , share , together } from "./share.js";
test.use( { isAlone: "older_keys" } );
test.setTimeout( 180_000 );
const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );
const watch = ( page ) => page.evaluate( () => { window.asked = []; Ask.show = async ( heading , text ) => { window.asked.push( text ); return false; }; } );
const asked = ( page ) => page.evaluate( () => window.asked );
const keepUp = ( page ) => page.evaluate( () => Sharing.keepUp( Page.current ) );
// settled says yes to whatever this browser asks before a test begins, and gives it. It depends on the tests
// before whether there is anything.
const settled = ( page ) => page.evaluate( async () => {
	const { show } = Ask;
	const said = [];
	Ask.show = async ( heading , text ) => { said.push( text ); return true; };
	try { await Sharing.keepUp( Page.current ); } finally { Ask.show = show; }
	return said;
});

// capture keeps what a device has: its account key, owner secret and the secrets of the list of a doc.
const capture = ( page , id ) => page.evaluate( async ( id ) => {
	const page = Page.current;
	const collection = page.collections.find( ( { name } ) => name === "cards" );
	await Docs.sync( page , collection );
	const copy = Docs.copy( page , collection );
	const { newest , all } = copy.keys;
	const { item } = copy.find( id );
	const number = copy.lists.newest( item.list.id ).secret.number;
	return { me: page.me.id , number: newest , own: Crypt.base64( all.get( newest ).own ) , owner: Crypt.base64( Owner.secret ) , collection: copy.id , list: item.list.id , secretNumber: number , secret: Crypt.base64( copy.lists.secret( item.list.id , number ) ) };
} , id );
// removeDevice is what the shell does for a removed device: a new owner secret and new account keys.
const removeDevice = ( page ) => page.evaluate( async () => { await Owner.open(); await Owner.renew( () => false , [] , true ); await Keys.of( Page.current.me.id , true ); return ( await Keys.of( Page.current.me.id ) ).newest; } );
const listOf = ( page , id ) => page.evaluate( async ( id ) => {
	const c = Page.current.collections.find( ( { name } ) => name === "cards" );
	await Docs.sync( Page.current , c );
	return Docs.copy( Page.current , c ).find( id ).item.list?.id ?? null;
} , id );
const listNow = ( page , list ) => page.evaluate( async ( list ) => { const { lists , ask } = await Sharing.open( Page.current ); await lists.load( ask , [ { id: list } ] , true ); return lists.newest( list ).secret.number; } , list );

const inOld = ( page , id , old ) => page.evaluate( async ( [ id , old ] ) => {
	const collection = Docs.collection( Page.current , { collection: "cards" } );
	await Docs.sync( Page.current , collection );
	const copy = Docs.copy( Page.current , collection );
	const { item } = copy.find( id );
	try {
		const key = Crypt.open( Crypt.subkey( Crypt.fromBase64( old.secret ) , "list.collection" , old.collection ) , "doc.key.list" , [ old.collection , item.uuid , item.list.id , item.list.secret ] , Crypt.fromBase64( item.sealed.key ) );
		return { secret: item.list.secret , opened: new TextDecoder().decode( Crypt.open( key , "doc.body" , [ item.uuid , item.revision ] , Crypt.fromBase64( item.sealed.body ) ) ) };
	} catch ( error ) { return { secret: item.list.secret , opened: error.constructor.name }; }
} , [ id , old ] );
const removeOther = async ( page , host ) => {
	await page.goto( `${host.address}/_host/account` );
	const rows = page.locator( "#devices-list li" );
	await expect( rows.first() ).toBeVisible();
	const button = rows.filter( { hasText: "Last used" } ).getByRole( "button" ).first();
	const count = await rows.count();
	await button.click();
	await button.click();
	await expect( rows ).toHaveCount( count - 1 );
};


for ( const whose of [ "the manager" , "a reader" ] ) test( `what is shared gets a new secret once ${whose} removes a device` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		const id = whose === "a reader" ? "s1-reader" : "s1-manager";
		const group = await run( mine , ( id ) => host.groups.create( id ) , id );
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "read" } ] ) );
		await make( mine , `${id}-group` , { group: group.id } );
		const one = whose === "a reader" ? page : owner;
		await another( browser , async ( device ) => {
			await signIn( device , await linkOf( one , host ) );
			const frame = await openApp( device , host );
			await read( frame , id );
			const old = await device.evaluate( async ( id ) => {
				const collection = Docs.collection( Page.current , { collection: "cards" } );
				await Docs.sync( Page.current , collection );
				const copy = Docs.copy( Page.current , collection );
				const of = ( id ) => { const found = copy.find( id ); return found && { collection: copy.id , number: found.item.list.secret , secret: Crypt.base64( copy.lists.secret( found.item.list.id , found.item.list.secret ) ) }; };
				return { shared: of( id ) , group: of( `${id}-group` ) };
			} , id );
			await removeOther( one , host );
			const out = await device.evaluate( () => Transport.send( "owner.read" ).catch( ( { code } ) => code ) );
			// Everybody opens the app again, twice, and their browsers do what is due.
			for ( const person of [ one , owner , page , owner ] ) { await openApp( person , host ); await keepUp( person ); }
			const again = await openApp( owner , host );
			await set( again , id , "written after the removal" );
			if ( old.group ) await run( again , ( id ) => host.docs.create( "cards" , { title: "made after the removal" } , { id: `${id}-new` , group: undefined } ).then( () => "" ) , id );
			await make( again , `${id}-late` , { group: group.id } );
			const said = { out , shared: await inOld( owner , id , old.shared ) , before: old.shared.number };
			if ( old.group ) said.groupDocMadeLater = await inOld( owner , `${id}-late` , old.group );
			// The device has the old secret, and nothing written later opens with it.
			expect( [ out , Boolean( old.shared ) ] ).toEqual( [ "not_signed_in" , true ] );
			expect( said.shared.secret ).toBeGreaterThan( old.shared.number );
			expect( said.shared.opened ).toBe( "CannotOpen" );
			if ( old.group ) expect( said.groupDocMadeLater.opened ).toBe( "CannotOpen" );
		});
	});
});

for ( const lie of [ "none" , "list" ] ) test( `a new doc in a group${lie === "list" ? " whose last version is by a removed device" : ""}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		const id = `s2-${lie}`;
		const group = await run( mine , ( id ) => host.groups.create( id ) , id );
		await make( mine , id , { group: group.id } );
		const old = await capture( owner , id );
		await removeDevice( owner );
		await openApp( owner , host );
		// A new secret that the removed device does not have, so that nothing hangs on S1.
		await owner.evaluate( async ( list ) => { const { lists , ask } = await Sharing.open( Page.current ); await lists.load( ask , [ { id: list } ] , true ); await lists.save( ask , { id: list } , ( now ) => now , { isShut: true } ); } , old.list );
		const again = await openApp( owner , host );
		await watch( owner );
		await owner.evaluate( async ( [ old , lie ] ) => {
			const { lists , ask: go } = await Sharing.open( Page.current );
			await lists.load( go , [ { id: old.list } ] , true );
			const last = lists.lists.get( old.list ).versions.at( -1 );
			const secret = Crypt.random( 32 );
			const list = { ...last.list , number: last.list.number + 1 , previous: last.hash , secret: { number: last.list.secret.number + 1 , check: Crypt.base64( Crypt.subkey( secret , "list.check" ) ) , box: Crypt.base64( Crypt.boxPair( Crypt.subkey( secret , "list.box" ) ).publicKey ) } };
			const text = JSON.stringify( list );
			const { key } = await Crypt.signer( Crypt.subkey( Crypt.fromBase64( old.own ) , "account.sign" ) );
			const version = { text , signature: Crypt.base64( await Crypt.sign( key , "list.text" , [ text ] ) ) , by: old.me , key_number: old.number };
			const mine = ( await Trust.of( old.me , go , [ old.me ] ) ).get( old.me );
			const keys = [ { member: old.me , secret: list.secret.number , number: mine.newest , key: Crypt.base64( Crypt.sealBox( Crypt.fromBase64( mine.keys.get( mine.newest ).box ) , "list.key" , [ old.list , list.secret.number , old.me ] , secret ) ) } ];
			window.forged = { secret , number: list.secret.number , real: last.list.secret.number };
			window.sent = [];
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( lie === "list" && verb === "lists.read" ) {
					const asked = input.lists.find( ( one ) => one.id === old.list );
					const answer = await ask.call( this , page , verb , { ...input , lists: input.lists.map( ( one ) => one.id === old.list && one.after ? { ...one , after: Math.min( one.after , list.number - 1 ) } : one ) } , ...rest );
					for ( const item of answer.items ) if ( item.id === old.list ) {
						if ( ( asked?.after ?? 0 ) < list.number ) item.versions = [ ...item.versions , version ];
						Object.assign( item , { keys , due: null } );
					}
					return answer;
				}
				if ( verb.startsWith( "docs." ) && /batch|put|save/.test( verb ) ) window.sent.push( structuredClone( input ) );
				return ask.call( this , page , verb , input , ...rest );
			};
			// Another tab, or a reload, has the lists read again.
			const collection = Docs.collection( Page.current , { collection: "cards" } );
			await Docs.sync( Page.current , collection );
			await Docs.copy( Page.current , collection ).lists.load( ( verb , input ) => Docs.ask( Page.current , verb , input ) , [ { id: old.list } ] , true ).catch( ( error ) => { if ( lie === "none" ) throw error; } );
		} , [ old , lie ] );
		const made = await run( again , ( id , group ) => host.docs.create( "cards" , { title: "a secret written later" , lines: [] } , { id: `${id}-later` , group } ).then( () => "" , ( error ) => error.code ) , id , group.id );
		const said = await owner.evaluate( ( [ old ] ) => {
			const all = [];
			const find = ( value ) => { if ( value && typeof value === "object" ) { if ( value.secret_number && value.body ) all.push( value ); Object.values( value ).forEach( find ); } };
			find( window.sent );
			return { asked: window.asked , forged: window.forged.number , real: window.forged.real , sent: all.map( ( one ) => {
				try {
					const key = Crypt.open( Crypt.subkey( window.forged.secret , "list.collection" , old.collection ) , "doc.key.list" , [ old.collection , one.uuid , old.list , one.secret_number ] , Crypt.fromBase64( one.key ) );
					return new TextDecoder().decode( Crypt.open( key , "doc.body" , [ one.uuid , one.revision ] , Crypt.fromBase64( one.body ) ) );
				} catch ( error ) { return `${one.secret_number} ${error.constructor.name}`; }
			})};
		} , [ old ] );
		expect( said.sent.join( " " ) ).not.toContain( "a secret written later" );
		// Without the forged version it goes under the real one, or nowhere.
		if ( lie === "none" ) expect( made ).toBe( "" );
	});
});

for ( const key of [ "old" , "random" ] ) test( `a view link by ${key === "old" ? "a removed device" : "nobody"} gets nothing` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		const id = `r3-${key}`;
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "change" } ] ) );
		const old = await capture( owner , id );
		await removeDevice( owner );
		const again = await openApp( owner , host );
		await owner.evaluate( async ( list ) => { const { lists , ask } = await Sharing.open( Page.current ); await lists.load( ask , [ { id: list } ] , true ); await lists.save( ask , { id: list } , ( now ) => now , { isShut: true } ); } , old.list );
		await settled( owner );
		await watch( owner );
		await set( again , id , "written after the removal" );
		const said = await owner.evaluate( async ( [ old , id , which ] ) => {
			const own = Crypt.random( 32 );
			const pair = Crypt.boxPair( own );
			const link = Transport.newId();
			const text = JSON.stringify( { id: link , kind: "view" , app: Page.current.app.id , list: old.list , collections: [ old.collection ] , key: Crypt.base64( pair.publicKey ) } );
			const { key } = await Crypt.signer( which === "old" ? Crypt.subkey( Crypt.fromBase64( old.own ) , "account.sign" ) : Crypt.random( 32 ) );
			const shown = { id: link , kind: "view" , text , signature: Crypt.base64( await Crypt.sign( key , "link.text" , [ text ] ) ) , by: old.me , key_number: old.number , made: new Date().toISOString() , works: true , from: 1 };
			const { ask } = Docs;
			let got = null;
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "links.keys" && input.id === link ) { got = input; return {}; }
				const answer = await ask.call( this , page , verb , input , ...rest );
				return verb === "lists.due" ? { ...answer , links: [ ...answer.links , shown ] } : answer;
			};
			await Sharing.keepUp( Page.current );
			Docs.ask = ask;
			const said = { asked: window.asked , got: Boolean( got ) };
			if ( !got ) return said;
			const keys = Crypt.openBox( pair , "link.keys" , [ link , got.from , got.to ] , Crypt.fromBase64( got.key ) );
			const collection = Docs.collection( Page.current , { collection: "cards" } );
			await Docs.sync( Page.current , collection );
			const { item } = Docs.copy( Page.current , collection ).find( id );
			const at = ( item.list.secret - got.from ) * 32;
			const docKey = Crypt.open( keys.slice( at , at + 32 ) , "doc.key.list" , [ old.collection , item.uuid , item.list.id , item.list.secret ] , Crypt.fromBase64( item.sealed.key ) );
			said.openedByHost = new TextDecoder().decode( Crypt.open( docKey , "doc.body" , [ item.uuid , item.revision ] , Crypt.fromBase64( item.sealed.body ) ) );
			return said;
		} , [ old , id , key ] );
		expect( said ).toEqual( { asked: [] , got: false } );
	});
});

for ( const key of [ "old" , "random" ] ) test( `a person whom ${key === "old" ? "a removed device" : "nobody"} vouches for gets nothing` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		const id = `r4-${key}`;
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "change" } ] ) );
		const old = await capture( owner , id );
		await removeDevice( owner );
		await openApp( owner , host );
		await settled( owner );
		await watch( owner );
		const said = await owner.evaluate( async ( [ old , other , which ] ) => {
			const [ person , account , secret , own ] = [ Transport.newId() , Transport.newId() , Crypt.random( 32 ) , Crypt.random( 32 ) ];
			const first = await PersonKey.make( person , 1 , secret );
			const pair = Crypt.boxPair( Crypt.subkey( own , "account.box" ) );
			const text = JSON.stringify( { account , number: 1 , box: Crypt.base64( pair.publicKey ) , sign: Crypt.base64( ( await Crypt.signer( Crypt.subkey( own , "account.sign" ) ) ).publicKey ) } );
			const signature = Crypt.base64( await Crypt.sign( ( await Owner.signer( secret ) ).key , "account.public" , [ text ] ) );
			const hash = Crypt.hashText( first.text );
			const { key } = await Crypt.signer( which === "old" ? Crypt.subkey( Crypt.fromBase64( old.own ) , "account.sign" ) : Crypt.random( 32 ) );
			const known = [ { account: old.me , number: old.number , hash , signature: Crypt.base64( await Crypt.sign( key , "person.known" , [ person , Crypt.fromBase64( hash ) ] ) ) } ];
			const mallory = { account , person , is_owner: false , texts: [ first ] , keys: [ { text , signature } ] , known };
			const id = Crypt.listFor( "list.everyone" , [ Page.current.instance.id ] );
			const { ask } = Docs;
			let got = null;
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "lists.save" && JSON.parse( input.text ).id === id ) { got = input; throw new HostError( 400 , { code: "caught" , message: "" , source: "host" } ); }
				if ( verb === "people.keys" ) {
					const answer = await ask.call( this , page , verb , { ...input , accounts: input.accounts.filter( ( one ) => one !== account ) } , ...rest );
					return { ...answer , items: [ ...answer.items , ...input.accounts.includes( account ) ? [ mallory ] : [] ] };
				}
				const answer = await ask.call( this , page , verb , input , ...rest );
				return verb === "lists.due" ? { ...answer , everyone: { id , accounts: [ { account: old.me , can: "change" , manages: true } , { account: other , can: "change" , manages: false } , { account , can: "read" , manages: false } ] } } : answer;
			};
			await Sharing.keepUp( Page.current );
			const state = Trust.accounts.get( `${old.me} ${account}` )?.state;
			Docs.ask = ask;
			const said = { asked: window.asked , state , saved: Boolean( got ) };
			if ( !got ) return said;
			const list = JSON.parse( got.text );
			said.isMember = list.members.some( ( one ) => one.account === account );
			const mine = got.keys.find( ( { member } ) => member === account );
			if ( mine ) {
				const opened = Crypt.openBox( pair , "list.key" , [ id , list.secret.number , account ] , Crypt.fromBase64( mine.key ) );
				said.hasSecretOfEveryone = Crypt.base64( Crypt.subkey( opened , "list.check" ) ) === list.secret.check;
			}
			return said;
		} , [ old , other , key ] );
		expect( said.state ).not.toBe( "vouched" );
		expect( [ said.isMember ?? false , said.hasSecretOfEveryone ?? false ] ).toEqual( [ false , false ] );
	});
});

for ( const isLying of [ false , true ] ) test( `${isLying ? "another text by a removed device about" : "the texts about"} the key of somebody` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		const id = `s5-${isLying}`;
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "change" } ] ) );
		const theirs = await openApp( page , host );
		await read( theirs , id );
		const old = await capture( page , id );
		await removeDevice( page );
		await openApp( page , host );
		await openApp( owner , host );
		// The owner's browser has seen the newest key.
		const before = await owner.evaluate( async ( other ) => {
			const me = Page.current.me.id;
			const one = ( await Trust.of( me , ( verb , input ) => Docs.ask( Page.current , verb , input ) , [ other ] ) ).get( other );
			await new Promise( ( resolve ) => { setTimeout( resolve , 800 ); } );
			return { state: one.state , newest: one.newest , kept: await Store.kept( "people" , one.person ) };
		} , other );
		await openApp( owner , host );
		await watch( owner );
		const said = await owner.evaluate( async ( [ old , other , isLying ] ) => {
			const me = Page.current.me.id;
			const [ secret , own ] = [ Crypt.random( 32 ) , Crypt.random( 32 ) ];
			const pair = Crypt.boxPair( Crypt.subkey( own , "account.box" ) );
			const { ask } = Docs;
			let got = null;
			Docs.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "lists.save" ) { got = input; throw new HostError( 400 , { code: "caught" , message: "" , source: "host" } ); }
				const answer = await ask.call( this , page , verb , input , ...rest );
				if ( verb === "people.keys" && isLying ) for ( const item of answer.items ) if ( item.account === other ) {
					const [ first ] = item.texts;
					const { person } = JSON.parse( first.text );
					item.texts = [ first , await PersonKey.make( person , 2 , secret , { hash: Crypt.hashText( first.text ) , secret: Crypt.fromBase64( old.owner ) } ) ];
					const text = JSON.stringify( { account: other , number: 2 , box: Crypt.base64( pair.publicKey ) , sign: Crypt.base64( ( await Crypt.signer( Crypt.subkey( own , "account.sign" ) ) ).publicKey ) } );
					item.keys = [ item.keys.find( ( one ) => JSON.parse( one.text ).number === 1 ) , { text , signature: Crypt.base64( await Crypt.sign( ( await Owner.signer( secret ) ).key , "account.public" , [ text ] ) ) } ];
				}
				return answer;
			};
			const { lists , ask: go } = await Sharing.open( Page.current );
			let code = "";
			try {
				await lists.load( go , [ { id: old.list } ] , true );
				await lists.save( go , { id: old.list } , ( now ) => now , { isShut: true } );
			} catch ( error ) { code = error.code ?? String( error ); }
			const said = { code , asked: window.asked , state: Trust.accounts.get( `${me} ${other}` )?.state };
			const theirs = got?.keys.find( ( { member } ) => member === other );
			if ( theirs ) {
				const list = JSON.parse( got.text );
				try {
					const opened = Crypt.openBox( pair , "list.key" , [ list.id , list.secret.number , other ] , Crypt.fromBase64( theirs.key ) );
					said.hostHasNewSecret = Crypt.base64( Crypt.subkey( opened , "list.check" ) ) === list.secret.check;
				} catch ( error ) { said.hostHasNewSecret = error.constructor.name; }
			}
			return said;
		} , [ old , other , isLying ] );
		expect( said.hostHasNewSecret === true ).toBe( false );
		expect( said.code ).toBe( isLying ? "key_changed" : "caught" );
	});
});

for ( const isLost of [ false , true ] ) test( `a doc by a removed device${isLost ? ", after the host said that it was lost" : ""}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		const id = `r6-${isLost}`;
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "change" } ] ) );
		const old = await capture( owner , id );
		await removeDevice( owner );
		const again = await openApp( owner , host );
		await set( again , id , "written after the removal" );
		await watch( owner );
		const said = await owner.evaluate( async ( [ old , id , isLost ] ) => {
			const page = Page.current;
			const collection = Docs.collection( page , { collection: "cards" } );
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			const before = structuredClone( copy.find( id ).item );
			const key = Crypt.random( 32 );
			const { signer } = { signer: ( await Crypt.signer( Crypt.subkey( Crypt.fromBase64( old.own ) , "account.sign" ) ) ).key };
			const list = { ...before.list , secret: old.secretNumber };
			const item = { ...before , revision: before.revision + 1 , list };
			const wrapped = Crypt.seal( Crypt.subkey( Crypt.fromBase64( old.secret ) , "list.collection" , copy.id ) , "doc.key.list" , [ copy.id , item.uuid , list.id , list.secret ] , key );
			const body = Crypt.seal( key , "doc.body" , [ item.uuid , item.revision ] , Crypt.utf8( JSON.stringify( { title: "forged by the host" , lines: [] } ) ) );
			item.sealed = { action: Transport.newId() , key: Crypt.base64( wrapped ) , key_number: old.number , body: Crypt.base64( body ) };
			item.sealed.signature = Crypt.base64( await Crypt.sign( signer , "doc.shared" , copy.fields( item , item.sealed , wrapped , body ) ) );
			const { ask } = Docs;
			const steps = [ ...isLost ? [ { lost: [ { list: list.id } ] , items: [] } ] : [] , { lost: [] , items: [ item ] } ];
			Docs.ask = async function( page , verb , input , ...rest ) {
				const answer = await ask.call( this , page , verb , input , ...rest );
				return verb === "docs.changes" && steps.length > 0 ? { ...answer , ...steps.shift() , more: false } : answer;
			};
			// The page can also look by itself, and then that look gets what is made up here.
			const [ codes , { take } ] = [ [] , Copy.prototype ];
			Copy.prototype.take = function( given , ...rest ) {
				const isForged = given.items?.some( ( { sealed } ) => sealed?.signature === item.sealed.signature );
				const taken = take.call( this , given , ...rest );
				if ( isForged ) codes.push( taken.then( () => "" , ( error ) => error.code ?? String( error ) ) );
				return taken;
			};
			for ( let left = 10; steps.length > 0 && left > 0; left-- ) await Docs.sync( page , collection ).catch( () => {} );
			Copy.prototype.take = take;
			Docs.ask = ask;
			const now = copy.find( id );
			return { codes: await Promise.all( codes ) , signedNow: before.sealed.key_number , forgedWith: old.number , secretNow: before.list.secret , forgedSecret: list.secret , title: now ? copy.read( now.item ).title : null , asked: window.asked };
		} , [ old , id , isLost ] );
		expect( said.codes ).toEqual( [ "bad_doc" ] );
		expect( said.title ).not.toBe( "forged by the host" );
	});
});

async function script( host , key , verb , input ) {
	const answer = await fetch( `${host.address}/_host/api` , { method: "POST" , headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` } , body: JSON.stringify( { verb , input: { collection: "cards" , ...input } } ) } );
	const { error , result } = await answer.json();
	return error?.code ?? result.id;
}
const pick = ( owner , key_access ) => owner.evaluate( async ( key_access ) => {
	await Manage.goTo( "/_host/security" );
	const found = await Transport.send( "security.read" );
	const last = ( await Security.all( found ) ).at( -1 );
	await Owner.catchUp();
	await Transport.send( "security.save" , await Picks.write( { host: { level: "balanced" , key_access } , instances: [] , people: [] } , last , Owner.version.list.key_number , Owner.secret ) );
} , key_access );

const evil = ( page , key ) => page.evaluate( async ( key ) => {
	const [ , id , text ] = key.split( "." );
	const signer = await Crypt.signer( Crypt.subkey( Crypt.fromBase64( text ) , "key.sign" ) );
	window.evil = async ( copy , item , data ) => {
		const number = copy.keys.newest;
		const docKey = Crypt.random( 32 );
		const wrapped = Crypt.seal( Keys.forCollection( copy.keys.all.get( number ) , copy.id ) , "doc.key.account" , [ copy.id , item.uuid , number ] , docKey );
		const revision = item.revision + 1;
		const body = Crypt.seal( docKey , "doc.body" , [ item.uuid , revision ] , Crypt.utf8( JSON.stringify( data ) ) );
		const next = { id: item.id , uuid: item.uuid , revision , deleted: false , owner: item.owner , created_at: item.created_at , changed_at: new Date().toISOString() };
		const sealed = { action: Transport.newId() , key: Crypt.base64( wrapped ) , key_number: number , body: Crypt.base64( body ) , right: id };
		sealed.signature = Crypt.base64( await Crypt.sign( signer.key , "doc.change" , copy.fields( next , sealed , wrapped , body ) ) );
		return { ...next , mode: "end-to-end" , sealed };
	};
} , key );
for ( const isLying of [ false , true ] ) test( `a key changes a doc after no key may${isLying ? ", and the host hides its right" : ""}` , async ( { owner , host } ) => {
	const id = `s7-${isLying}`;
	await make( await openApp( owner , host ) , id );
	await pick( owner , "chosen" );
	const key = await keyFor( owner , host , `Left ${isLying}` , "write" );
	await openApp( owner , host );
	await keepUp( owner );
	await script( host , key , "docs.set" , { id , fields: { title: "by the key" } } );
	const real = await owner.evaluate( async ( right ) => ( await Docs.ask( Page.current , "rights.read" , {} ) ).rights.find( ( { text } ) => JSON.parse( text ).id === right ) , key.split( "." )[ 1 ] );
	await pick( owner , "none" );
	await openApp( owner , host );
	await evil( owner , key );
	const said = await owner.evaluate( async ( [ right , id , isLying , real ] ) => {
		const { ask } = Docs;
		Docs.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			return verb === "rights.read" && isLying ? { ...answer , rights: answer.rights.filter( ( { text } ) => JSON.parse( text ).id !== right ) , ended: [] , docs: [] , deletions: [] } : answer;
		};
		await Granting.keepUp( Page.current , {} );
		const { list } = await ask.call( Docs , Page.current , "rights.read" , {} );
		const collection = Docs.collection( Page.current , { collection: "cards" } );
		await Docs.sync( Page.current , collection );
		const copy = Docs.copy( Page.current , collection );
		const item = await window.evil( copy , copy.find( id ).item , { title: "written by the key after the pick" , lines: [] } );
		Docs.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			return verb === "docs.changes" ? { ...answer , items: [ item ] , rights: { [ right ]: real } , rights_lists: { [ Page.current.me.id ]: list } } : answer;
		};
		const code = await Docs.sync( Page.current , collection ).then( () => "" , ( error ) => error.code );
		Docs.ask = ask;
		return { hadRight: Boolean( real ) , access: Picks.own( Page.current ).key_access , onList: Object.hasOwn( JSON.parse( list.text ).rights , right ) , code , title: copy.read( copy.find( id ).item ).title };
	} , [ key.split( "." )[ 1 ] , id , isLying , real ] );
	expect( said.hadRight ).toBe( true );
	expect( said.onList ).toBe( false );
	expect( said.title ).toBe( "by the key" );
	await pick( owner , "chosen" );
});

test( "the form for a key shows every collection that the host names" , async ( { owner , host } ) => {
	await make( await openApp( owner , host ) , "r8" );
	await owner.goto( `${host.address}/_host/keys` );
	const body = owner.locator( "#manage-body" );
	await body.getByRole( "button" , { name: "Make a key" , exact: true } ).waitFor();
	const known = await owner.evaluate( async () => {
		const { accounts } = await Transport.send( "api_keys.choices" , {} );
		const page = await Page.openAccount( accounts[ 0 ].id );
		const { collections } = await Docs.ask( page , "rights.read" , {} );
		window.names = collections;
		window.firsts = await Firsts.of( "collections" , page.instance.id );
		return { apps: accounts[ 0 ].apps , collections , firsts: window.firsts };
	});
	await owner.evaluate( () => {
		const { send } = Transport;
		Transport.send = async function( verb , ...rest ) {
			const answer = await send.call( this , verb , ...rest );
			if ( verb === "api_keys.choices" ) for ( const { apps } of answer.accounts ) for ( const app of apps ) if ( Object.hasOwn( app.collections , "cards" ) ) app.collections.notes = true;
			return answer;
		};
		const { ask } = Docs;
		window.saved = [];
		Docs.ask = async function( page , verb , input , ...rest ) {
			if ( verb === "rights.save" ) window.saved.push( input );
			return ask.call( this , page , verb , input , ...rest );
		};
	});
	const button = body.getByRole( "button" , { name: "Make a key" , exact: true } );
	await button.click();
	await body.getByLabel( "Name" , { exact: true } ).fill( "One app" );
	await body.getByLabel( "What it can open" ).selectOption( "app" );
	await body.locator( "select:visible" ).filter( { hasText: "Notes" } ).last().selectOption( { label: "Test" } );
	const shown = await body.innerText();
	await button.click();
	await body.getByLabel( "Key" , { exact: true } ).waitFor();
	const got = await owner.evaluate( () => ( { rights: window.saved.flatMap( ( { rights = [] } ) => rights.map( ( { text } ) => JSON.parse( text ).collections ) ) , subkeys: window.saved.flatMap( ( { subkeys = [] } ) => subkeys.map( ( { item } ) => item ) ) , names: window.names } ) );
	expect( shown ).toContain( "notes (Read and change)" );
});

test( "what counted before a device was removed is signed again" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		await make( mine , "again" );
		await answering( owner , "yes" , () => share( mine , "again" , [ { account: other , can: "read" } ] ) );
		const link = await answering( owner , "yes" , () => run( mine , () => host.links.make( { collection: "cards" , id: "again" } ) ) );
		const newest = await removeDevice( owner );
		// The host is shared with other tests, which left things of their own.
		const list = await listOf( owner , "again" );
		const signed = () => owner.evaluate( async ( [ link , list , other ] ) => {
			const { items } = await Transport.send( "signed.read" );
			const { ask } = await Sharing.open( Page.current );
			const { person } = ( await Trust.of( Page.current.me.id , ask , [ other ] ) ).get( other );
			const { links , known , lists } = items.find( ( { account } ) => account === Page.current.me.id );
			return [ links.find( ( { id } ) => id === link )?.key_number , known.find( ( one ) => one.person === person )?.number , lists.find( ( { id } ) => id === list )?.key_number ];
		} , [ link.id , list , other ] );
		await expect.poll( signed , { timeout: 20_000 } ).toEqual( [ newest , newest , newest ] );
		// The link shows what comes later too, and nobody was asked anything.
		const frame = await openApp( owner , host );
		expect( await set( frame , "again" , "later" ) ).toBe( "" );
		expect( await read( await openApp( page , host ) , "again" ) ).toBe( "later" );
		await expect.poll( () => owner.evaluate( ( id ) => Docs.ask( Page.current , "lists.due" , {} ).then( ( { links } ) => links.some( ( one ) => one.id === id ) ) , link.id ) , { timeout: 20_000 } ).toBe( false );
		// Nobody signs for the account of somebody else.
		const wrong = await page.evaluate( ( [ account , id ] ) => Transport.send( "signed.link" , { account , id , signature: "AAAA" , key_number: 1 } ).then( () => "" , ( { code } ) => code ) , [ await owner.evaluate( () => Page.current.me.id ) , link.id ] );
		expect( wrong ).toBe( "not_found" );
	});
});

test( "a link shows what is new while a question is still open" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await make( mine , "waits" );
		await answering( owner , "yes" , () => share( mine , "waits" , [ { account: other , can: "read" } ] ) );
		const link = await answering( owner , "yes" , () => run( mine , () => host.links.make( { collection: "cards" , id: "waits" } ) ) );
		const isDue = () => owner.evaluate( ( id ) => Docs.ask( Page.current , "lists.due" , {} ).then( ( { links } ) => links.some( ( one ) => one.id === id ) ) , link.id );
		// The new secret comes from a page that is closed before it gets to the link.
		await owner.evaluate( () => { Links.follow = async () => {}; Links.keepUp = async () => {}; } );
		await removeDevice( owner );
		await expect.poll( isDue , { timeout: 20_000 } ).toBe( true );
		await owner.evaluate( ( person ) => Firsts.keep( "unsure" , Page.current.me.id , { links: [] , known: [ { person , name: "Somebody" , hash: "AAAA" } ] } ) , crypto.randomUUID() );
		await openApp( owner , host );
		await expect( owner.locator( "#ask-text" ) ).toBeVisible( { timeout: 20_000 } );
		await expect.poll( isDue , { timeout: 5000 } ).toBe( false );
		await expect( owner.locator( "#ask-text" ) ).toBeVisible();
		await owner.evaluate( () => Firsts.keep( "unsure" , Page.current.me.id , null ) );
	});
});

test( "a list whose last version is by a removed device asks before anything goes under it" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await make( mine , "asks" );
		await answering( owner , "yes" , () => share( mine , "asks" , [ { account: other , can: "read" } ] ) );
		// As in a browser that knows nothing yet, after a renewal that did not get to sign it again.
		await owner.evaluate( async () => { Renewing.renewed = async () => {}; Sharing.keepUp = async () => {}; await Owner.open(); await Owner.renew( () => false , [] , true ); } );
		const list = await owner.evaluate( async () => {
			await Docs.sync( Page.current , Docs.collection( Page.current , { collection: "cards" } ) );
			return Docs.copy( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ).find( "asks" ).item.list.id;
		});
		await owner.goto( `${host.address}/_host/account` );
		await owner.evaluate( ( id ) => Store.keep( "lists" , id , null ) , list );
		const frame = await openApp( owner , host );
		await owner.evaluate( () => { Sharing.keepUp = async () => {}; } );
		expect( await answering( owner , "no" , () => set( frame , "asks" , "no" ) ) ).toBe( "unproven_list" );
		expect( await read( frame , "asks" ) ).toBe( "asks" );
		const again = await openApp( owner , host );
		await owner.evaluate( () => { Sharing.keepUp = async () => {}; } );
		const before = await listNow( owner , list );
		expect( await answering( owner , "yes" , () => set( again , "asks" , "yes" ) ) ).toBe( "" );
		// A yes also makes a new secret, because that one may be known to the device.
		expect( await listNow( owner , list ) ).toBe( before + 1 );
	});
});
