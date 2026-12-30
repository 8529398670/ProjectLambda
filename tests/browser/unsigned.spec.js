// What a dishonest host gets without any key: with what nobody signs, with docs that this browser forgot, and
// with questions that went away.
import { expect , frameOf , test } from "./fixtures.js";
import { make , openApp , read , run , together } from "./share.js";
import { set , watch , keepUp , agree , syncAll , capture , removeDevice , tools , forger , pause } from "./forging.js";
test.use( { isAlone: "unsigned" } );
test.setTimeout( 180_000 );

const titleOf = ( page , id ) => page.evaluate( ( id ) => {
	const copy = Docs.copy( Page.current , Docs.collection( Page.current , { collection: "cards" } ) );
	const doc = copy.docs.get( copy.ids.get( id ) );
	let title;
	try { title = copy.dataOf( copy.find( id ) ).title; } catch ( error ) { title = String( error.code ?? error ); }
	return { title , item: { ...doc?.item , sealed: Boolean( doc?.item.sealed ) , data: undefined } };
} , id );
const makeRoom = async ( owner , host , old ) => {
	await owner.goto( `${host.address}/_host/account` );
	await owner.waitForFunction( () => typeof Owner === "object" && Owner.isOpen );
	await owner.evaluate( ( [ collection , me ] ) => SavedPages.endDocs( `${collection} ${me}` ) , [ old.collection , old.me ] );
	await owner.goto( `${host.address}/_host/account` );
	await owner.waitForFunction( () => typeof Owner === "object" && Owner.isOpen );
	await tools( owner ); await forger( owner ); await watch( owner );
};

// The browser made room. First an unsigned deletion of the doc, then a state by the removed device's key.
for ( const isLost of [ false , true ] ) for ( const isFirst of [ false , true ] ) test( `a deletion that nobody signed ${isFirst ? "first" : "not first"}, then the older key, ${isLost ? "after the browser made room" : "with the doc there"}` , async ( { owner , host } ) => {
	const id = `a-${isLost}-${isFirst}`;
	await make( await openApp( owner , host ) , id );
	const old = await capture( owner , id );
	await removeDevice( owner );
	for ( let i = 0; i < 2; i++ ) { expect( await read( await openApp( owner , host ) , id ) ).toBe( id ); await syncAll( owner ); }
	if ( isLost ) await makeRoom( owner , host , old );
	else { await owner.goto( `${host.address}/_host/account` ); await owner.waitForFunction( () => typeof Owner === "object" && Owner.isOpen ); await tools( owner ); await forger( owner ); await watch( owner ); }
	await owner.evaluate( ( [ old , id , isFirst ] ) => {
		window.said = { rounds: 0 , codes: [] };
		const { ask } = Docs;
		Docs.ask = async function( page , verb , input , ...rest ) {
			const answer = await ask.call( this , page , verb , input , ...rest );
			if ( verb !== "docs.changes" ) return answer;
			const copy = Docs.copy( page , Docs.collection( page , { collection: "cards" } ) );
			const known = copy.docs.get( copy.ids.get( id ) )?.item;
			window.said.before ??= { lost: known?.lost , was_signed: Boolean( known?.was_signed ) , synced_at: known?.synced_at , heard: await Trust.heardOf( old.me ) };
			const others = answer.items.filter( ( one ) => one.id !== id );
			const { uuid , revision } = window.said.at ??= { uuid: known.uuid , revision: known.revision };
			if ( isFirst && window.said.rounds++ === 0 ) return { ...answer , items: [ ...others , { id , uuid , revision , deleted: true , owner: old.me } ] };
			window.said.item ??= ( await window.forge( copy , old , { id , uuid , revision , owner: old.me } , "forged" ) ).item;
			return { ...answer , items: [ ...others , window.said.item ] };
		};
	} , [ old , id , isFirst ] );
	await owner.evaluate( () => Shell.visit( "/test" ) );
	const frame = await frameOf( owner );
	await owner.evaluate( async () => { for ( let i = 0; i < 3; i++ ) window.said.codes.push( await Docs.sync( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ).then( () => "" , ( error ) => error.code ?? String( error ) ) ); } );
	const said = { ...await owner.evaluate( () => ( { ...window.said , item: undefined , asked: window.asked } ) ) , ...await titleOf( owner , id ) , page: await run( frame , ( id ) => host.docs.list( "cards" ).then( ( all ) => all.find( ( one ) => one.id === id )?.data.title ) , id ) };
	expect( said.title ).not.toBe( "forged" );
});

// No removed device at all. The host gives something that nobody signed in place of an end-to-end doc.
for ( const isLost of [ false , true ] ) test( `a plain doc in place of an own end-to-end one, ${isLost ? "after the browser made room" : "with the doc there"}` , async ( { owner , host } ) => {
	const id = `b-${isLost}`;
	await make( await openApp( owner , host ) , id );
	await syncAll( owner );
	const old = await capture( owner , id );
	if ( isLost ) await makeRoom( owner , host , old );
	else { await owner.goto( `${host.address}/_host/account` ); await owner.waitForFunction( () => typeof Owner === "object" && Owner.isOpen ); await tools( owner ); await forger( owner ); await watch( owner ); }
	await owner.evaluate( ( id ) => {
		window.said = { codes: [] };
		// What the host says of the collection when the page opens. Nobody signs that.
		const { collection } = Docs;
		Docs.collection = function( ...all ) { const found = collection.apply( this , all ); if ( found.name === "cards" ) found.new_docs = "host-readable"; return found; };
		const { ask } = Docs;
		Docs.ask = async function( page , verb , input , ...rest ) {
			const answer = await ask.call( this , page , verb , input , ...rest );
			if ( verb !== "docs.changes" ) return answer;
			const copy = Docs.copy( page , Docs.collection( page , { collection: "cards" } ) );
			const known = copy.docs.get( copy.ids.get( id ) )?.item;
			window.said.at ??= { uuid: known.uuid , revision: known.revision + 1 , wasLost: known.lost === true , wasSigned: Boolean( known.was_signed ?? known.sealed ) };
			const { uuid , revision } = window.said.at;
			return { ...answer , items: [ ...answer.items.filter( ( one ) => one.id !== id ) , { id , uuid , revision , mode: "host-readable" , owner: page.me.id , created_at: new Date().toISOString() , changed_at: new Date().toISOString() , data: JSON.stringify( { title: "forged" , lines: [] } ) } ] };
		};
	} , id );
	await owner.evaluate( () => Shell.visit( "/test" ) );
	const frame = await frameOf( owner );
	await owner.evaluate( async () => { for ( let i = 0; i < 2; i++ ) window.said.codes.push( await Docs.sync( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ).then( () => "" , ( error ) => error.code ?? String( error ) ) ); } );
	const said = { ...await owner.evaluate( () => ( { ...window.said , asked: window.asked } ) ) , ...await titleOf( owner , id ) , page: await run( frame , ( id ) => host.docs.list( "cards" ).then( ( all ) => all.find( ( one ) => one.id === id )?.data.title ) , id ) };
	expect( said.title ).not.toBe( "forged" );
});

// The same with a shared doc, which the host can have the browser forget whenever it wants.
for ( const isLost of [ false , true ] ) test( `a plain doc in place of a shared one, ${isLost ? "with its list held back first" : "with the doc there"}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine } ) => {
		const id = `c-${isLost}`;
		const group = await run( mine , ( id ) => host.groups.create( id ) , id );
		expect( await make( mine , id , { group: group.id } ) ).toBe( "" );
		await syncAll( owner ); await watch( owner ); await tools( owner ); await forger( owner );
		const said = await owner.evaluate( async ( [ id , isLost ] ) => {
			const [ page , collection ] = [ Page.current , Docs.collection( Page.current , { collection: "cards" } ) ];
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			const { uuid , revision , list } = copy.find( id ).item;
			if ( isLost ) await window.withhold( page , collection , list.id );
			const wasLost = copy.docs.get( uuid ).item.lost === true;
			collection.new_docs = "host-readable";
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				const answer = await ask.call( this , page , verb , input , ...rest );
				return verb === "docs.changes" ? { ...answer , items: [ { id , uuid , revision: revision + 1 , mode: "host-readable" , owner: page.me.id , created_at: new Date().toISOString() , changed_at: new Date().toISOString() , data: JSON.stringify( { title: "forged" , lines: [] } ) } ] } : answer;
			};
			const code = await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) );
			return { code , wasLost , asked: window.asked };
		} , [ id , isLost ] );
		Object.assign( said , await titleOf( owner , id ) , { page: await run( await frameOf( owner ) , ( id ) => host.docs.list( "cards" ).then( ( all ) => all.find( ( one ) => one.id === id )?.data.title ) , id ) } );
		expect( said.title ).not.toBe( "forged" );
	});
});

// A doc that is new, under a group that this browser knows, signed with the older key of the account itself.
for ( const inGroup of [ false , true ] ) test( `a new doc by the older key of the account itself, ${inGroup ? "in a group" : "alone"}` , async ( { owner , browser , host } ) => {
	const id = `d-${inGroup}`;
	await together( { owner , browser , host } , "Alex" , async ( { mine } ) => {
		const group = await run( mine , ( id ) => host.groups.create( id ) , id );
		expect( await make( mine , id , { group: group.id } ) ).toBe( "" );
		const old = await capture( owner , id );
		await removeDevice( owner );
		await openApp( owner , host ); await agree( owner ); await keepUp( owner );
		for ( let i = 0; i < 2; i++ ) { await read( await openApp( owner , host ) , id ); await syncAll( owner ); }
		await watch( owner ); await tools( owner ); await forger( owner );
		const said = await owner.evaluate( async ( [ old , inGroup , id ] ) => {
			const [ page , collection ] = [ Page.current , Docs.collection( Page.current , { collection: "cards" } ) ];
			await Docs.sync( page , collection );
			const copy = Docs.copy( page , collection );
			const like = { ...copy.find( id ).item };
			if ( !inGroup ) { delete like.list; delete like.by; }
			const { item } = await window.forge( copy , inGroup ? old : { ...old , list: undefined } , { ...like , id: `${id}-new` , uuid: Transport.newId() , revision: 0 } , "forged" );
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , ...rest ) {
				const answer = await ask.call( this , page , verb , input , ...rest );
				return verb === "docs.changes" ? { ...answer , items: [ item ] } : answer;
			};
			const state = await window.state( copy , old.me );
			const code = await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) );
			return { code , state , old: old.number , newest: copy.keys.newest , secret: copy.lists.newest( old.list ).secret.number , oldSecret: old.secretNumber , asked: window.asked };
		} , [ old , inGroup , id ] );
		Object.assign( said , await titleOf( owner , `${id}-new` ) );
		// In a group it can be from long ago, so there it asks.
		expect( said.asked.length ).toBe( inGroup ? 1 : 0 );
		expect( said.title ).not.toBe( "forged" );
	});
});

// Another tab, open since before the removal, saves something and so sets back since when the browser had
// every change.
for ( const hasTab of [ false , true ] ) test( `the older key ${hasTab ? "after an old tab saved something" : "with no old tab"}` , async ( { owner , host } ) => {
	const id = `e-${hasTab}`;
	const mine = await openApp( owner , host );
	await make( mine , id ); await make( mine , `${id}-2` );
	await syncAll( owner );
	const old = await capture( owner , id );
	const tab = await owner.context().newPage();
	const theirs = await openApp( tab , host );
	expect( await read( theirs , id ) ).toBe( id );
	await syncAll( tab );
	// The host tells this tab nothing any more.
	await tab.evaluate( () => { window.mark = 1; window.refused = 0; const { ask } = Docs; Docs.ask = function( page , verb , ...rest ) { if ( verb === "docs.changes" ) { window.refused++; return Promise.reject( Docs.failure( 500 , "busy" , "withheld" ) ); } return ask.call( this , page , verb , ...rest ); }; } );
	await removeDevice( owner );
	for ( let i = 0; i < 2; i++ ) { expect( await read( await openApp( owner , host ) , id ) ).toBe( id ); await syncAll( owner ); }
	const headOf = () => owner.evaluate( async ( old ) => ( { synced_at: ( await Store.read( `${old.collection} ${old.me}` ) ).head.synced_at , heard: ( await Trust.heardOf( old.me ) ).at } ) , old );
	const first = await headOf();
	let there;
	// The up-to-date tab is on another page by then, so only the old one saves.
	await owner.goto( `${host.address}/_host/account` ); await owner.waitForFunction( () => typeof Owner === "object" && Owner.isOpen );
	if ( hasTab ) {
		const wrote = await set( theirs , `${id}-2` , "a usual change" ).catch( ( error ) => String( error ).slice( 0 , 200 ) );
		await pause( tab );
		there = { wrote , ...await tab.evaluate( () => ( { mark: window.mark , refused: window.refused , syncedAt: Docs.copy( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ).syncedAt } ) ).catch( ( error ) => ( { error: String( error ).slice( 0 , 200 ) } ) ) };
	}
	await tab.close();
	const second = await headOf();
	await owner.goto( `${host.address}/_host/account` ); await owner.waitForFunction( () => typeof Owner === "object" && Owner.isOpen );
	await tools( owner ); await forger( owner ); await watch( owner );
	await owner.evaluate( ( [ old , id ] ) => {
		window.said = { codes: [] };
		const { ask } = Docs;
		Docs.ask = async function( page , verb , input , ...rest ) {
			const answer = await ask.call( this , page , verb , input , ...rest );
			if ( verb !== "docs.changes" ) return answer;
			const copy = Docs.copy( page , Docs.collection( page , { collection: "cards" } ) );
			window.said.state ??= await window.state( copy , old.me );
			window.said.item ??= ( await window.forge( copy , old , copy.docs.get( copy.ids.get( id ) ).item , "forged" ) ).item;
			return { ...answer , items: [ ...answer.items.filter( ( one ) => one.id !== id ) , window.said.item ] };
		};
	} , [ old , id ] );
	await owner.evaluate( () => Shell.visit( "/test" ) );
	await frameOf( owner );
	await owner.evaluate( async () => { window.said.codes.push( await Docs.sync( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ).then( () => "" , ( error ) => error.code ?? String( error ) ) ); } );
	const said = { there , first , second , ...await owner.evaluate( () => ( { ...window.said , item: undefined , asked: window.asked } ) ) , ...await titleOf( owner , id ) };
	expect( said.title ).not.toBe( "forged" );
});

// A question that went away without an answer comes again, but not on the same page.
test( "an unanswered question about older changes and about a list" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const said = await owner.evaluate( async () => {
		const answers = [];
		let count = 0;
		Ask.show = async () => { count++; return answers.shift(); };
		const page = Page.current;
		const context = { ask: ( verb , input ) => Docs.ask( page , verb , input ) , me: page.me.id };
		const id = Transport.newId();
		const lists = { isProven: () => false , lists: new Map( [ [ id , { versions: [ { list: { members: [] } , by: context.me , hash: "h" } ] } ] ] ) , accept: async () => true };
		const got = {};
		for ( const [ name , ask ] of [ [ "older" , () => Sharing.olderIsRight( context , "x 1" , context.me ) ] , [ "list" , () => Sharing.believe( { ...context , lists } , id ) ] ] ) {
			answers.splice( 0 , 9 , null , true );
			count = 0;
			const all = [ await ask() , await ask() , count ];
			// Another page.
			Page.current = { ...page };
			all.push( await ask() , count );
			Page.current = page;
			got[ name ] = all;
		}
		return got;
	});
	expect( said ).toEqual( { older: [ false , false , 1 , true , 2 ] , list: [ false , false , 1 , true , 2 ] } );
});

// The host gives a collection of the person a second name. A key for that name would open the collection.
// It can also have been given another name, so it asks.
test( "a collection that this browser knows under another name" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const said = await owner.evaluate( async () => {
		const { id , name } = Docs.collection( Page.current , { collection: "cards" } );
		const { instance } = Page.current;
		const asked = [];
		let answer = false;
		Ask.show = async ( heading , text ) => { asked.push( text ); return answer; };
		const sure = () => Firsts.sure( instance.id , { recipes: id } , [ "recipes" ] ).then( () => "" , ( error ) => error.code );
		const codes = [ await sure() ];
		const before = await Firsts.of( "collections" , instance.id );
		answer = true;
		codes.push( await sure() , await sure() );
		const after = await Firsts.of( "collections" , instance.id );
		return { codes , asked: asked.map( ( text ) => text.includes( `recipes is what this browser knows as ${name}` ) ) , before: before.recipes ?? null , after: [ after.recipes === id , name in after ] };
	});
	expect( said ).toEqual( { codes: [ "bad_right" , "" , "" ] , asked: [ true , true ] , before: null , after: [ true , false ] } );
});

// Nothing was lost and no device removed. First an unsigned deletion of an end-to-end doc, then a plain one.
for ( const how of [ "plain" , "older" ] ) test( `a deletion that nobody signed in a collection that the host calls readable, then ${how}` , async ( { owner , host } ) => {
	const id = `h-${how}`;
	await make( await openApp( owner , host ) , id );
	const old = await capture( owner , id );
	if ( how === "older" ) await removeDevice( owner );
	for ( let i = 0; i < 2; i++ ) { expect( await read( await openApp( owner , host ) , id ) ).toBe( id ); await syncAll( owner ); }
	await watch( owner ); await tools( owner ); await forger( owner );
	const said = await owner.evaluate( async ( [ old , id , how ] ) => {
		const [ page , collection ] = [ Page.current , Docs.collection( Page.current , { collection: "cards" } ) ];
		const copy = Docs.copy( page , collection );
		const { uuid , revision , sealed } = copy.find( id ).item;
		const plain = { id , uuid , owner: old.me , mode: "host-readable" , created_at: new Date().toISOString() , changed_at: new Date().toISOString() };
		let item = { ...plain , revision: revision + 1 , deleted: true };
		collection.new_docs = "host-readable";
		const { ask } = Docs;
		Docs.ask = async function( page , verb , input , ...rest ) {
			const answer = await ask.call( this , page , verb , input , ...rest );
			return verb === "docs.changes" ? { ...answer , items: [ item ] } : answer;
		};
		const codes = [];
		const next = async () => codes.push( await Docs.sync( page , collection ).then( () => "" , ( error ) => error.code ?? String( error ) ) );
		await next();
		const isGone = !copy.find( id );
		const state = await window.state( copy , old.me );
		item = how === "plain" ? { ...plain , revision: revision + 2 , data: JSON.stringify( { title: "forged" , lines: [] } ) } : ( await window.forge( copy , old , { id , uuid , revision: revision + 1 , owner: old.me } , "forged" ) ).item;
		await next();
		return { wasSealed: Boolean( sealed ) , isGone , codes , state , asked: window.asked };
	} , [ old , id , how ] );
	Object.assign( said , await titleOf( owner , id ) );
	expect.soft( said.isGone ).toBe( false );
	expect( said.title ).not.toBe( "forged" );
});

// Closing the question about switching a collection.
test( "a closed question about switching comes again" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const said = await owner.evaluate( async () => {
		const answers = [ null , true ];
		let count = 0;
		Ask.show = async () => { count++; return answers.shift(); };
		const page = Page.current;
		const collection = { ...Docs.collection( page , { collection: "cards" } ) , mode: { number: 7 } };
		const got = [];
		for ( let i = 0; i < 2; i++ ) got.push( await Switching.mayRun( page , collection , true , 1 , [] ) );
		return { got , count };
	});
	expect( said.count ).toBe( 2 );
});
