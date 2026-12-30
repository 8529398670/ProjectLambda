// Sharing as an app and a person do it: docs, groups, the screens for both, and what the browsers
// of managers do by themselves. sharereadable.spec.js does the same with docs that the host can read.
import { another , expect , invite , isOpen , join , test } from "./fixtures.js";
import { answering , listed , make , openApp , read , run , share , shareTests , together } from "./share.js";

// Each file has a host of its own, because these leave people, docs and settings behind.
test.use( { isAlone: "sharing screens" } );
shareTests( false );

test( "an invite leads to a group, and an app can be for a group only" , async ( { owner , browser , host } ) => {
	const mine = await openApp( owner , host );
	const instance = await owner.evaluate( () => Page.current.instance.id );
	const group = ( await run( mine , () => host.groups.create( "Club" ) ) ).id;
	expect( await make( mine , "club" , { group } ) ).toBe( "" );
	const link = await invite( owner , host , "user" , { groups: [ group ] } );
	await another( browser , async ( page ) => {
		await join( page , link , "Mika" );
		await isOpen( page );
		const theirs = await openApp( page , host );
		expect( await listed( theirs ) ).toEqual( [] );
		// The browser of whoever manages the group does it by itself, once.
		await openApp( owner , host );
		await owner.evaluate( () => Sharing.keepUp( Page.current ) );
		expect( await listed( theirs ) ).toEqual( [ "club" ] );
		const due = () => owner.evaluate( () => Docs.ask( Page.current , "lists.due" , {} ).then( ( { joins } ) => joins.length ) );
		expect( await due() ).toBe( 0 );

		const limit = ( input ) => owner.evaluate( ( input ) => Transport.send( "app_rights.save" , input ) , { instance , ...input } );
		const app = await owner.evaluate( () => Page.current.app.id );
		await limit( { app , is_limited: true } );
		// The page is closed at once.
		await read( theirs , "club" ).catch( () => {} );
		await expect( page.locator( "#screen-nothing" ) ).toBeVisible();
		await limit( { app , is_limited: true , groups: [ group ] } );
		const again = await openApp( page , host );
		expect( await read( again , "club" ) ).toBe( "club" );
		// Off the group they are out, and are not put back.
		await answering( page , "yes" , () => run( again , ( id ) => host.groups.leave( id ) , group ).catch( () => {} ) );
		await expect( page.locator( "#screen-nothing" ) ).toBeVisible();
		await page.goto( `${host.address}/test` );
		await expect( page.locator( "#screen-nothing" ) ).toBeVisible();
		expect( await due() ).toBe( 0 );
		await limit( { app } );
		// What another test here gave everybody can have come by now.
		expect( await listed( await openApp( page , host ) ) ).not.toContain( "club" );
	});
});

test( "what an app may not do without asking" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		// A group that the person made outside of the app.
		const club = await owner.evaluate( () => Sharing.makeGroup( Page.current , { name: "Asked club" , members: [] } , true ) );
		const change = ( more ) => run( mine , ( id , member ) => host.groups.change( id , member ).then( () => "" ) , club.id , { account: other , can: "read" , ...more } );
		expect( await answering( owner , "no" , () => change( {} ) ) ).toBe( "not_allowed" );
		for ( const work of [ ( id ) => host.groups.rename( id , "Mine" ) , ( id ) => host.groups.delete( id ) , ( id ) => host.groups.leave( id ) ] ) {
			expect( await answering( owner , "no" , () => run( mine , work , club.id ) ) ).toBe( "not_allowed" );
		}
		expect( await answering( owner , "no" , () => make( mine , "in-club" , { group: "Asked club" } ) ) ).toBe( "not_allowed" );

		// A page does not go by lists.
		expect( await make( mine , "by-list" , { list: club.id } ) ).toBe( "bad_input" );

		// Letting somebody pass a doc on is more than sharing it.
		await make( mine , "managed" );
		await answering( owner , "yes" , () => share( mine , "managed" , [ { account: other , can: "read" } ] ) );
		const managing = [ { account: other , can: "change" , manages: true } ];
		expect( await answering( owner , "no" , () => share( mine , "managed" , managing ) ) ).toBe( "not_allowed" );
		expect( await answering( owner , "yes" , () => share( mine , "managed" , managing ) ) ).toEqual( [ "Alex change" , "Sam change" ] );
	});
});

test( "whoever a host says came with an invite is asked about" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		const { id } = await run( mine , () => host.groups.create( "Close" ) );
		// They came with an invite that named no group.
		const welcome = () => owner.evaluate( ( [ id , account ] ) => Sharing.open( Page.current ).then( ( context ) => Sharing.welcome( Page.current , context , [ { id , accounts: [ { account , can: "change" } ] } ] ) ) , [ id , other ] );
		const members = () => run( mine , ( id ) => host.groups.members( id ).then( ( all ) => all.length ) , id );
		await answering( owner , "no" , welcome );
		expect( await members() ).toBe( 1 );
		// A no stays one.
		await welcome();
		expect( await members() ).toBe( 1 );
	});
});

test( "lists and groups that the host made do not count" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , theirs , sam , other } ) => {
		const { id } = await run( mine , () => host.groups.create( "Real" ) );
		await make( mine , "taken-list" );
		const got = await owner.evaluate( async ( id ) => {
			const context = await Sharing.open( Page.current );
			await context.lists.load( context.ask , [ { id } ] );
			const { isHosts } = context.lists;
			context.lists.isHosts = ( one ) => one === id;
			const failed = ( work ) => work().then( () => "" , ( { code } ) => code );
			try {
				return [
					await failed( () => Sharing.check( Page.current , context , [ { group: id } ] ) ),
					await failed( () => context.lists.save( context.ask , { id: Transport.newId() , kind: "list" } , () => [ Sharing.manager( context.me ) , { group: id , can: "read" } ] ) ),
				];
			} finally {
				context.lists.isHosts = isHosts;
			}
		} , id );
		expect( got ).toEqual( [ "bad_list" , "bad_list" ] );

		// Somebody else makes the list that a doc would get, and leaves it. They know its secret.
		const uuid = await owner.evaluate( () => Docs.ask( Page.current , "docs.get" , { collection: "cards" , id: "taken-list" } ).then( ( item ) => item.uuid ) );
		const collection = await owner.evaluate( () => Docs.collection( Page.current , { collection: "cards" } ).id );
		const taken = await theirs.page().evaluate( async ( [ collection , uuid , owner ] ) => {
			const { lists , ask , me } = await Sharing.open( Page.current );
			const id = Crypt.listFor( "list.doc" , [ collection , uuid ] , "0" );
			await lists.save( ask , { id , kind: "list" } , () => [ Sharing.manager( me ) , Sharing.manager( owner ) ] );
			await lists.save( ask , { id } , ( now ) => now.filter( ( { account } ) => account !== me ) );
			return id;
		} , [ collection , uuid , sam ] );
		await answering( owner , "yes" , () => share( mine , "taken-list" , [ { account: other , can: "read" } ] ) );
		const list = await owner.evaluate( () => Docs.ask( Page.current , "docs.get" , { collection: "cards" , id: "taken-list" } ).then( ( item ) => item.list.id ) );
		expect( list ).not.toBe( taken );
		expect( await read( theirs , "taken-list" ) ).toBe( "taken-list" );
	});
});

test( "a right that ended opens nothing that comes later" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , sam , other } ) => {
		await make( mine , "ended" );
		const sent = await owner.evaluate( async ( [ me , other ] ) => {
			const { lists , ask } = await Sharing.open( Page.current );
			const id = Transport.newId();
			const sent = [];
			const watch = ( verb , input , act ) => {
				if ( verb === "lists.save" ) sent.push( input.keys.map( ( { member } ) => member === me ? "me" : "other" ).sort() );
				return ask( verb , input , act );
			};
			const members = ( until ) => [ Sharing.manager( me ) , { account: other , can: "read" , until } ];
			const at = ( seconds ) => new Date( Date.now() + seconds * 1000 ).toISOString().replace( /\.\d+/ , "" );
			await lists.save( watch , { id , kind: "list" } , () => members( at( -60 ) ) );
			// More time brings the secret.
			await lists.save( watch , { id } , () => members( at( 3600 ) ) );
			return sent;
		} , [ sam , other ] );
		expect( sent ).toEqual( [ [ "me" ] , [ "other" ] ] );
	});
});

test( "no secret goes to somebody whom nobody has checked" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		await answering( owner , "yes" , () => run( mine , ( account ) => host.groups.create( "Unsure" , [ { account , can: "read" } ] ) , other ) );
		const id = await run( mine , () => host.groups.list().then( ( all ) => all.find( ( { name } ) => name === "Unsure" ).id ) );
		// A browser that never saw them, and a host that has no voucher for them.
		await owner.evaluate( async ( account ) => {
			const me = Page.current.me.id;
			const { person , first , last } = Trust.accounts.get( `${me} ${account}` );
			Trust.accounts.set( `${me} ${account}` , { ...Trust.accounts.get( `${me} ${account}` ) , state: "new" } );
			Trust.remember( person , { first , last , isUnchecked: true } );
			Docs.sent = 0;
			const { ask } = Docs;
			Docs.ask = async function( page , verb , input , act ) {
				if ( verb === "lists.save" ) Docs.sent++;
				const answer = await ask.call( this , page , verb , input , act );
				if ( verb === "people.keys" ) for ( const item of answer.items ) if ( item.account === account ) item.known = [];
				if ( verb === "lists.read" ) for ( const item of answer.items ) item.due ??= "2026-12-26T00:00:00Z";
				return answer;
			};
		} , other );
		const renew = () => owner.evaluate( ( id ) => Sharing.open( Page.current ).then( ( context ) => Sharing.renew( Page.current , context , { id , due: "2026-12-26T00:00:00Z" , gone: [] , waiting: [] } ) ).then( () => "" , ( { code } ) => code ) , id );
		expect( await answering( owner , "no" , renew ) ).toBe( "not_allowed" );
		// What the browser does by itself does not ask again, and does not go on either.
		expect( await renew() ).toBe( "unchecked" );
		expect( await owner.evaluate( () => Docs.sent ) ).toBe( 0 );
		// It is still so after the keys were looked up anew.
		const state = await owner.evaluate( ( account ) => {
			Trust.accounts.clear();
			return Trust.of( Page.current.me.id , ( verb , input ) => Docs.ask( Page.current , verb , input ) , [ account ] ).then( ( found ) => found.get( account ).state );
		} , other );
		expect( state ).toBe( "new" );
		await owner.evaluate( () => Sharing.declined.clear() );
		expect( await answering( owner , "yes" , renew ) ).toBe( "" );
	});
});
