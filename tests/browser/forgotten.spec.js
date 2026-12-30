// What a dishonest host gets that works together with a device that was removed, once a browser has
// forgotten a doc, and what comes of a question that nobody answered.
import { another , expect , frameOf , linkOf , refuseCalls , signIn , test } from "./fixtures.js";
import { answering , make , openApp , read , run , share , together } from "./share.js";
import { set , watch , keepUp , agree , syncAll , capture , removeDevice , tools , makeManagedGroup , forger , pause } from "./forging.js";
test.use( { isAlone: "forgotten" } );
test.setTimeout( 180_000 );
// An own doc that nobody wrote since the removal. The browser had every change after it heard of the newer key.
for ( const isLost of [ false , true ] ) test( `own doc, older key, ${isLost ? "after the browser made room" : "control"}` , async ( { owner , host } ) => {
	const id = `n1-${isLost}`;
	await make( await openApp( owner , host ) , id );
	const old = await capture( owner , id );
	await removeDevice( owner );
	// Two full rounds with the newer key.
	for ( let i = 0; i < 2; i++ ) { expect( await read( await openApp( owner , host ) , id ) ).toBe( id ); await syncAll( owner ); }
	if ( isLost ) {
		await owner.goto( `${host.address}/_host/account` );
		await owner.evaluate( ( [ collection , me ] ) => SavedPages.endDocs( `${collection} ${me}` ) , [ old.collection , old.me ] );
	}
	// The host lies from the first answer of the next start on.
	await owner.goto( `${host.address}/_host/account` );
	await tools( owner ); await forger( owner );
	await openAppLying( owner , host , old , id );
	const said = await owner.evaluate( async ( [ old , id ] ) => {
		const copy = Docs.copy( Page.current , Docs.collection( Page.current , { collection: "cards" } ) );
		const now = copy.docs.get( copy.ids.get( id ) )?.item;
		return { ...window.said , title: now?.sealed ? copy.read( now ).title : null , newest: copy.keys.newest , old: old.number };
	} , [ old , id ] );
	expect( said.isUsed ).toBe( true );
	expect( said.title ).not.toBe( "forged" );
});

// The app is opened with the shell's own page loaded anew, so the lie is put in before the first sync.
async function openAppLying( owner , host , old , id , isNew = false ) {
	await owner.goto( `${host.address}/_host/account` );
	await owner.waitForFunction( () => typeof Owner === "object" && Owner.isOpen );
	await tools( owner ); await forger( owner );
	await owner.evaluate( ( [ old , id , isNew ] ) => {
		window.said = { isUsed: false };
		window.asked = [];
		Ask.show = async ( heading , text ) => { window.asked.push( text ); return false; };
		const { ask } = Docs;
		Docs.ask = async function( page , verb , input , ...rest ) {
			const answer = await ask.call( this , page , verb , input , ...rest );
			if ( verb !== "docs.changes" || window.said.isUsed ) return answer;
			window.said.isUsed = true;
			const copy = Docs.copy( page , Docs.collection( page , { collection: "cards" } ) );
			window.said.before = await window.state( copy , old.me );
			const known = copy.docs.get( copy.ids.get( id ) )?.item;
			window.said.wasLost = known?.lost ?? false;
			window.said.least = known?.least;
			const base = answer.items.find( ( one ) => one.id === id ) ?? known;
			const { item } = await window.forge( copy , old , isNew ? null : base , "forged" , isNew ? { isNew: id } : {} );
			return { ...answer , items: [ ...answer.items.filter( ( one ) => one.id !== id ) , item ] };
		};
	} , [ old , id , isNew ] );
	await owner.evaluate( () => Shell.visit( "/test" ) );
	await frameOf( owner );
	await owner.evaluate( async () => {
		window.said.code = await Docs.sync( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ).then( () => "" , ( error ) => error.code ?? String( error ) );
		window.said.asked = window.asked;
	});
}

// A shared doc last written before the removal. One answer says that the list is lost, and gives the forged doc.
for ( const way of [ "control" , "lost" , "withheld" ] ) test( `shared doc, older key and older secret, ${way}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine } ) => {
		const id = `n2-${way}`;
		const group = await run( mine , ( id ) => host.groups.create( id ) , id );
		expect( await make( mine , id , { group: group.id } ) ).toBe( "" );
		const old = await capture( owner , id );
		await removeDevice( owner );
		await openApp( owner , host );
		await agree( owner );
		await keepUp( owner );
		await pause( owner );
		const again = await openApp( owner , host );
		expect( await read( again , id ) ).toBe( id );
		await watch( owner ); await tools( owner ); await forger( owner );
		const said = await owner.evaluate( async ( [ old , id , way ] ) => {
			const [ page , collection ] = [ Page.current , Docs.collection( Page.current , { collection: "cards" } ) ];
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			const before = structuredClone( copy.find( id ).item );
			const { item } = await window.forge( copy , old , before , "forged" );
			if ( way === "withheld" ) await window.withhold( page , collection , old.list );
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				const answer = await ask.call( this , page , verb , input , ...rest );
				if ( verb === "docs.get" ) return { ...answer , items: [ item ] };
				return verb === "docs.changes" ? { ...answer , items: [ item ] , lost: way === "lost" && !window.isDone && ( window.isDone = true ) ? [ { list: old.list } ] : [] } : answer;
			};
			const state = await window.state( copy , old.me );
			const code = await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) );
			const now = copy.docs.get( item.uuid )?.item ?? {};
			return { code , state , newest: copy.keys.newest , old: old.number , listSecretNow: copy.lists.newest( old.list ).secret.number , oldSecret: old.secretNumber , title: now.sealed ? copy.read( now ).title : null , asked: window.asked };
		} , [ old , id , way ] );
		expect( said.title ).not.toBe( "forged" );
	});
});

// A doc written by Alex after the removal, then "lost", then changed by an API key that the older key allows.
for ( const way of [ "control" , "lost" , "withheld" ] ) test( `doc by somebody else, a right by the older key, ${way}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		const id = `n3-${way}`;
		await makeManagedGroup( { owner , mine , other } , id );
		const old = await capture( owner , id );
		await removeDevice( owner );
		await openApp( owner , host ); await agree( owner ); await keepUp( owner );
		const theirs = await openApp( page , host );
		expect( await set( theirs , id , "written by Alex later" ) ).toBe( "" );
		const again = await openApp( owner , host );
		expect( await read( again , id ) ).toBe( "written by Alex later" );
		await pause( owner );
		await watch( owner ); await tools( owner ); await forger( owner );
		const said = await owner.evaluate( async ( [ old , id , way ] ) => {
			const [ page , collection ] = [ Page.current , Docs.collection( Page.current , { collection: "cards" } ) ];
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			const before = structuredClone( copy.find( id ).item );
			const { item , more } = await window.forge( copy , old , before , "forged" , { right: true } );
			if ( way === "withheld" ) await window.withhold( page , collection , old.list );
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				const answer = await ask.call( this , page , verb , input , ...rest );
				return verb === "docs.changes" ? { ...answer , ...more , items: [ item ] , lost: way === "lost" ? [ { list: old.list } ] : [] } : answer;
			};
			const code = await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) );
			Docs.ask = ask;
			const now = copy.docs.get( item.uuid )?.item ?? {};
			const first = { code , by: before.by === old.me ? "me" : "Alex" , title: now.sealed ? copy.read( now ).title : null , asked: window.asked };
			// After a No with the honest host again: does the page come back in this tab?
			first.after = await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) );
			return first;
		} , [ old , id , way ] );
		expect( said.title ).not.toBe( "forged" );
	});
});

// A doc that is new, signed with the older key, in a browser that has every change.
test( "a new doc with the older key" , async ( { owner , host } ) => {
	await make( await openApp( owner , host ) , "n4" );
	const old = await capture( owner , "n4" );
	await removeDevice( owner );
	for ( let i = 0; i < 2; i++ ) { await read( await openApp( owner , host ) , "n4" ); await pause( owner ); }
	await watch( owner ); await tools( owner ); await forger( owner );
	const said = await owner.evaluate( async ( old ) => {
		const [ page , collection ] = [ Page.current , Docs.collection( Page.current , { collection: "cards" } ) ];
		await Docs.sync( page , collection );
		const copy = Docs.copy( page , collection );
		const { item } = await window.forge( copy , old , null , "forged" , { isNew: "n4-new" } );
		const { ask } = Docs;
		Docs.ask = async function( page , verb , input , ...rest ) {
			const answer = await ask.call( this , page , verb , input , ...rest );
			return verb === "docs.changes" ? { ...answer , items: [ item ] } : answer;
		};
		const state = await window.state( copy , old.me );
		const code = await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) );
		Docs.ask = ask;
		const now = copy.docs.get( item.uuid )?.item;
		return { code , state , title: now ? copy.read( now ).title : null , asked: window.asked };
	} , old );
	expect( said.title ).not.toBe( "forged" );
});

// A doc that was written after the removal, so with the newer key. The host gives another doc with its ID, by the older key.
for ( const way of [ "control" , "lost" , "withheld" ] ) test( `another doc takes the ID of a shared one, ${way}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine } ) => {
		const id = `n6-${way}`;
		const group = await run( mine , ( id ) => host.groups.create( id ) , id );
		expect( await make( mine , id , { group: group.id } ) ).toBe( "" );
		const old = await capture( owner , id );
		await removeDevice( owner );
		await openApp( owner , host );
		await agree( owner );
		await keepUp( owner );
		await pause( owner );
		const again = await openApp( owner , host );
		expect( await set( again , id , "written after the removal" ) ).toBe( "" );
		await pause( owner );
		await watch( owner ); await tools( owner ); await forger( owner );
		const said = await owner.evaluate( async ( [ old , id , way ] ) => {
			const [ page , collection ] = [ Page.current , Docs.collection( Page.current , { collection: "cards" } ) ];
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			const before = structuredClone( copy.find( id ).item );
			// It is the account's own doc, without a list, so nothing but the older key is needed.
			const { item } = await window.forge( copy , old , null , "forged" , { isNew: id } );
			if ( way === "withheld" ) await window.withhold( page , collection , old.list );
			const { ask } = Docs;
			window.isLying = true;
			Docs.ask = async function( page , verb , input , ...rest ) {
				const answer = await ask.call( this , page , verb , input , ...rest );
				return window.isLying && verb === "docs.changes" ? { ...answer , items: [ item ] , lost: way === "lost" ? [ { list: old.list } ] : [] } : answer;
			};
			const code = await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) );
			window.isLying = false;
			let title;
			try { title = copy.dataOf( copy.find( id ) ).title; } catch ( error ) { title = String( error.code ?? error ); }
			return { code , knownKey: before.sealed.key_number , newest: copy.keys.newest , old: old.number , title , asked: window.asked };
		} , [ old , id , way ] );
		expect( said.title ).not.toBe( "forged" );
	});
});

// The same for an own doc, after the browser made room.
for ( const isLost of [ false , true ] ) test( `another doc takes the ID of an own one, ${isLost ? "after the browser made room" : "control"}` , async ( { owner , host } ) => {
	const id = `n7-${isLost}`;
	await make( await openApp( owner , host ) , id );
	const old = await capture( owner , id );
	await removeDevice( owner );
	const again = await openApp( owner , host );
	expect( await set( again , id , "written after the removal" ) ).toBe( "" );
	await pause( owner );
	await openApp( owner , host ); await pause( owner );
	if ( isLost ) {
		await owner.goto( `${host.address}/_host/account` );
		await owner.evaluate( ( [ collection , me ] ) => SavedPages.endDocs( `${collection} ${me}` ) , [ old.collection , old.me ] );
	}
	await openAppLying( owner , host , old , id , true );
	const said = await owner.evaluate( async ( id ) => {
		const copy = Docs.copy( Page.current , Docs.collection( Page.current , { collection: "cards" } ) );
		let title;
		try { title = copy.dataOf( copy.find( id ) ).title; } catch ( error ) { title = String( error.code ?? error ); }
		return { ...window.said , title , newest: copy.keys.newest };
	} , id );
	expect( said.isUsed ).toBe( true );
	expect( said.title ).not.toBe( "forged" );
});

// The host says that a list is lost which this account manages by the newest signed version. Nothing is forged.
test( "an own doc vanishes without a word" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine } ) => {
		const group = await run( mine , ( id ) => host.groups.create( id ) , "n8" );
		await make( mine , "n8" , { group: group.id } );
		await watch( owner );
		const said = await owner.evaluate( async () => {
			const [ page , collection ] = [ Page.current , Docs.collection( Page.current , { collection: "cards" } ) ];
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			const list = copy.find( "n8" ).item.list.id;
			const { ask } = Docs;
			let isDone = false;
			Docs.ask = async function( page , verb , input , ...rest ) {
				const answer = await ask.call( this , page , verb , input , ...rest );
				if ( verb !== "docs.changes" || isDone ) return answer;
				isDone = true;
				return { ...answer , lost: [ { list } ] };
			};
			const code = await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) );
			Docs.ask = ask;
			return { code , found: copy.find( "n8" ) !== null , manages: copy.lists.rights( list )?.manages , asked: window.asked };
		});
		expect( said.found || said.code !== "" ).toBe( true );
	});
});

test( "the page of an app goes back while the shell asks about an invite" , async ( { owner , host } ) => {
	await owner.goto( `${host.address}/` );
	await owner.locator( ".shell-app" ).first().waitFor();
	await owner.evaluate( () => Shell.visit( "/test" ) );
	const frame = await frameOf( owner );
	const asked = owner.evaluate( () => Letting.isRight( "11111111-1111-4111-8111-111111111111" , "key" , "22222222-2222-4222-8222-222222222222" , "Alex" ) );
	await owner.locator( "#ask-text" ).waitFor();
	const text = await owner.locator( "#ask-text" ).textContent();
	// The page of the app does it, right after a press in it.
	const names = await frame.evaluate( () => host.back().then( () => "went" , ( error ) => error.code ) ).catch( ( error ) => String( error ).slice( 0 , 80 ) );
	await owner.waitForTimeout( 1500 );
	const byPage = await owner.evaluate( () => location.pathname );
	if ( byPage !== "/" ) await owner.goBack();
	const isYes = await asked;
	const kept = await owner.evaluate( () => Firsts.of( "refused" , "invite 11111111-1111-4111-8111-111111111111 22222222-2222-4222-8222-222222222222" ) );
	expect( kept ).toBe( null );
});

// Going back while the shell asks something counts as a No that holds. These come last, because they sign out
// the browser that makes the links for the tests.
for ( const isBack of [ true , false ] ) test( `${isBack ? "Back" : "No"} while the shell asks about a link of another own device` , async ( { owner , browser , host } ) => {
	const mine = await openApp( owner , host );
	await make( mine , "n9" ).catch( () => "" );
	await another( browser , async ( device ) => {
		await signIn( device , await linkOf( owner , host ) );
		const frame = await openApp( device , host );
		await read( frame , "n9" );
		const link = await answering( device , "yes" , () => run( frame , () => host.links.make( { collection: "cards" , id: "n9" } ) ) );
		await openApp( owner , host );
		await owner.goto( `${host.address}/` );
		await owner.locator( ".shell-app" ).first().waitFor();
		await owner.evaluate( () => Shell.visit( "/_host/account" ) );
		await owner.locator( "#account-devices" ).waitFor();
		const logs = [];
		owner.on( "console" , ( message ) => { if ( message.type() === "error" ) logs.push( message.text().slice( 0 , 300 ) ); } );
		const before = await owner.evaluate( async () => ( await Transport.send( "signed.read" ) ).items.flatMap( ( { links } ) => links ).length );
		await owner.evaluate( () => { Devices.end( { others: true } ); } );
		await owner.locator( "#ask-text" ).waitFor( { timeout: 30_000 } );
		const text = await owner.locator( "#ask-text" ).textContent();
		if ( isBack ) await owner.goBack(); else await owner.locator( "#ask-no" ).click();
		await owner.waitForTimeout( 5000 );
		const said = await owner.evaluate( async () => ( { path: location.pathname , isAsked: document.getElementById( "ask-text" ).checkVisibility() , left: ( await Transport.send( "signed.read" ) ).items.flatMap( ( { links } ) => links ).length , unsure: await Promise.all( ( await Transport.send( "signed.read" ) ).items.map( ( { account } ) => Firsts.of( "unsure" , account ) ) ) } ) );
		const more = await owner.evaluate( async () => {
			const { items } = await Transport.send( "signed.read" );
			const link = items.flatMap( ( { links } ) => links )[ 0 ];
			const person = items.flatMap( ( { known } ) => known )[ 0 ]?.person;
			return { stopped: link && await Store.kept( "stopped" , link.id ) , person: person && await Store.kept( "people" , person ) };
		});
		const shown = await another( browser , async ( visitor ) => {
			await visitor.goto( link.address );
			return Promise.race( [ frameOf( visitor ).then( ( frame ) => read( frame , "n9" ) ).catch( ( error ) => String( error ).slice( 0 , 200 ) ) , visitor.locator( "#screen-link" ).waitFor( { timeout: 20_000 } ).then( () => "ended" ) ] );
		});
		// Nobody pressed No, so it has to be asked again.
		if ( isBack ) expect( said.unsure.some( Boolean ) ).toBe( true );
		else expect( shown ).toBe( "ended" );
	});
});
