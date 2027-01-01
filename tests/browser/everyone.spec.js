// The table of everyone: many at once, moving between groups, why somebody cannot open something,
// and adding somebody to another instance while their browser is away.
import { another , expect , frameOf , invite , isOpen , join , test } from "./fixtures.js";
import { answering , make , openApp , read , run , share , together } from "./share.js";
import { syncAll } from "./forging.js";

test.use( { isAlone: "everyone" } );
test.setTimeout( 240_000 );

const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );
const row = ( page , name ) => body( page ).locator( "[data-everyone] button.shell-row" , { hasText: name } );
const card = ( page , heading ) => body( page ).locator( ".card" , { has: page.getByRole( "heading" , { name: heading , exact: true } ) } );
const said = ( page ) => page.locator( "#manage-said" );
const tick = ( page , name ) => body( page ).getByLabel( `Choose ${name}` , { exact: true } );

async function people( page , host ) {
	await page.goto( `${host.address}/_host/people` );
	await card( page , "Invites" ).waitFor();
	await isOpen( page );
}

async function open( page , host , name ) {
	await people( page , host );
	await row( page , name ).click();
	await expect( page.locator( "#manage-heading" ) ).toHaveText( name );
}

// change ticks some and goes to the form for them.
async function change( page , host , names , what ) {
	await people( page , host );
	for ( const name of names ) await tick( page , name ).check();
	await button( page , `Change ${names.length}` ).click();
	await body( page ).getByLabel( "What to change" ).selectOption( { label: what } );
}

test( "two people get another role in one go, and it can be undone" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , () => together( { owner , browser , host } , "Blake" , async () => {
		await people( owner , host );
		await body( owner ).getByLabel( "Find somebody" ).fill( "bla" );
		await expect( row( owner , "Alex" ) ).toHaveCount( 0 );
		await expect( row( owner , "Blake" ) ).toHaveCount( 1 );
		await expect( tick( owner , "Blake" ) ).toBeEnabled();
		await body( owner ).getByLabel( "Find somebody" ).fill( "" );
		await expect( row( owner , "Alex" ) ).toHaveCount( 1 );
		await expect( tick( owner , "Sam" ) ).toBeDisabled();

		// Everybody who fits is meant, also the owner, who then stays as they are.
		await button( owner , "Choose all 3" ).click();
		await button( owner , "Change 3" ).click();
		await body( owner ).getByLabel( "Role" , { exact: true } ).selectOption( { label: "Viewer" } );
		await button( owner , "See who will change" ).click();
		await expect( body( owner ) ).toContainText( "Will change: 2" );
		await expect( body( owner ) ).toContainText( "Will not change: 1" );
		await expect( body( owner ) ).toContainText( "Nobody changes themselves here." );
		// Somebody else was faster, so it is shown anew first.
		await owner.evaluate( async () => {
			const { items } = await Transport.send( "everyone.list" , { search: "Alex" } );
			await Transport.send( "members.set_role" , { account: items[ 0 ].places[ 0 ].account , role: "viewer" } );
		});
		await button( owner , "Change 2" ).click();
		await expect( said( owner ) ).toContainText( "Something changed in the meantime" );
		await expect( body( owner ) ).toContainText( "It is like this already." );
		await button( owner , "Change 1" ).click();
		await expect( said( owner ) ).toHaveText( "Changed: 1." );
		await expect( row( owner , "Blake" ) ).toContainText( "Viewer" );

		await owner.keyboard.press( "ControlOrMeta+z" );
		await expect( row( owner , "Blake" ) ).toContainText( "User" );
		await expect( owner.locator( "body" ) ).toContainText( "People: 1." );
		await owner.keyboard.press( "ControlOrMeta+Shift+z" );
		await expect( row( owner , "Blake" ) ).toContainText( "Viewer" );
	}));
});

test( "somebody moves from one group to another" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Casey" , async ( { mine , theirs , other } ) => {
		const group = ( name , members ) => run( mine , ( name , members ) => host.groups.create( name , members ).then( ( { id } ) => id ) , name , members );
		const from = await answering( owner , "yes" , () => group( "Before" , [ { account: other , can: "change" } ] ) );
		const into = await group( "After" , [] );
		for ( const [ id , of ] of [ [ "of-before" , from ] , [ "of-after" , into ] ] ) {
			await make( mine , id );
			await share( mine , id , [ { group: of , can: "read" } ] );
		}
		expect( [ await read( theirs , "of-before" ) , await read( theirs , "of-after" ) ] ).toEqual( [ "of-before" , "not_found" ] );

		await change( owner , host , [ "Casey" ] , "Groups" );
		await body( owner ).getByLabel( "Take them out of" ).selectOption( { label: "Before" } );
		await body( owner ).getByLabel( "Put them into" ).selectOption( { label: "After" } );
		await button( owner , "See who will change" ).click();
		await button( owner , "Change 1" ).click();
		await expect( said( owner ) ).toHaveText( "Changed: 1." );
		await expect( row( owner , "Casey" ) ).toContainText( "After" );
		await expect( row( owner , "Casey" ) ).not.toContainText( "Before" );
		await expect.poll( async () => [ await read( theirs , "of-before" ) , await read( theirs , "of-after" ) ] ).toEqual( [ "not_found" , "of-after" ] );

		await owner.keyboard.press( "ControlOrMeta+z" );
		await expect( row( owner , "Casey" ) ).toContainText( "Before" );
		await expect( row( owner , "Casey" ) ).not.toContainText( "After" );
		await expect.poll( async () => [ await read( theirs , "of-before" ) , await read( theirs , "of-after" ) ] ).toEqual( [ "of-before" , "not_found" ] );
		await owner.keyboard.press( "ControlOrMeta+Shift+z" );
		await expect( row( owner , "Casey" ) ).toContainText( "After" );
	});
});

test( "whoever is moved while the host is stopped is in one of the two groups" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Gale" , async ( { mine , other } ) => {
		const group = ( name , members ) => run( mine , ( name , members ) => host.groups.create( name , members ).then( ( { id } ) => id ) , name , members );
		const one = await answering( owner , "yes" , () => group( "Left" , [ { account: other , can: "change" } ] ) );
		const both = [ one , await group( "Right" , [] ) ];
		const me = await owner.evaluate( () => Page.current.me.id );
		// Which of the two groups has them, as the host keeps it.
		const isIn = () => owner.evaluate( async ( [ me , both , other ] ) => {
			const page = await Page.openAccount( me );
			const found = await Promise.all( both.map( ( id ) => Sharing.groupMembers( page , { id } ) ) );
			return found.map( ( { items } ) => items.some( ( { account } ) => account === other ) );
		} , [ me , both , other ] );
		const counts = { done: 0 , stopped: 0 };
		for ( let round = 0; round < 12; round++ ) {
			const at = ( await isIn() ).indexOf( true );
			const moving = owner.evaluate( async ( [ me , out , into , other ] ) => {
				try {
					await Sharing.changeGroups( await Page.openAccount( me ) , [ { id: out , members: [ { account: other , can: null } ] } , { id: into , members: [ { account: other , can: "change" } ] } ] );
					return true;
				} catch { return false; }
			} , [ me , both[ at ] , both[ 1 - at ] , other ] );
			await owner.waitForTimeout( round * 60 );
			await host.kill();
			await host.relaunch();
			const isDone = await moving;
			// The first request can come before the host is back.
			let now;
			await expect( async () => { now = await isIn(); } ).toPass( { timeout: 20_000 } );
			expect( now.filter( Boolean ) ).toHaveLength( 1 );
			// What was answered is not lost.
			if ( isDone ) expect( now[ 1 - at ] ).toBe( true );
			counts[ isDone ? "done" : "stopped" ]++;
		}
		expect( counts.done ).toBeGreaterThan( 0 );
		expect( counts.stopped ).toBeGreaterThan( 0 );
	});
});

test( "why somebody cannot open an app or a doc, and the button that fixes it" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Drew" , async ( { page , mine } ) => {
		await make( mine , "private" );
		await change( owner , host , [ "Drew" ] , "Who can open an app" );
		await body( owner ).getByLabel( "App" , { exact: true } ).selectOption( { label: "Test" } );
		await body( owner ).getByLabel( "Who can open it" ).selectOption( { label: "They cannot open it" } );
		await button( owner , "See who will change" ).click();
		await button( owner , "Change 1" ).click();
		await expect( said( owner ) ).toHaveText( "Changed: 1." );

		await open( owner , host , "Drew" );
		const why = card( owner , "Why can't they open this?" );
		await why.getByLabel( "What they want to open" ).selectOption( { label: "Test" } );
		await why.getByRole( "button" , { name: "Find out" } ).click();
		await expect( why ).toContainText( "Test is switched off for Drew." );
		await why.getByRole( "button" , { name: "Let them open it" } ).click();
		await expect( said( owner ) ).toHaveText( "Saved." );
		await openApp( page , host );

		await open( owner , host , "Drew" );
		await why.getByLabel( "What they want to open" ).selectOption( { label: "A link" } );
		await why.getByLabel( "The link" ).fill( `${host.address}/test/card/private` );
		await why.getByRole( "button" , { name: "Find out" } ).click();
		await expect( why ).toContainText( "It is not shared with Drew. It belongs to Sam" );
	});
});

test( "somebody gets a new name, and hears of it" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Eddy" , async ( { page } ) => {
		await open( owner , host , "Eddy" );
		await card( owner , "Name" ).getByLabel( "Name" ).fill( "Eddie" );
		await card( owner , "Name" ).getByRole( "button" ).click();
		await expect( said( owner ) ).toHaveText( "Saved." );
		await expect( row( owner , "Eddie" ) ).toHaveCount( 1 );
		await page.goto( host.address );
		await expect( page.locator( "body" ) ).toContainText( "Sam changed what you are called here" );
	});
});

test( "whoever is added to another instance opens what was shared before their browser was there" , async ( { owner , browser , host } ) => {
	// openAt opens the app with the account in that instance.
	const openAt = async ( page , account ) => {
		await openApp( page , host );
		await page.evaluate( ( account ) => { Switch.open( account , "/test" ); } , account );
		await page.waitForFunction( ( account ) => Page.current?.me.id === account , account );
		return frameOf( page );
	};
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await join( page , link , "Frankie" );
		await owner.evaluate( () => Letting.vouch() );
		await openApp( owner , host );
		await syncAll( owner );
		const own = await owner.evaluate( async () => {
			const { items } = await Transport.send( "accounts.list" );
			const { items: apps } = await Transport.send( "apps.all" );
			const { items: collections } = await Transport.send( "collections.all" );
			const from = items[ 0 ].instance.id;
			const { instance } = await Transport.send( "instances.make" , { name: "Second" , from , apps: apps.filter( ( one ) => one.slug === "test" ).map( ( { id } ) => id ) , collections: collections.filter( ( one ) => one.instance.id === from ).map( ( { name } ) => name ) } );
			return InstanceList.makeAccount( instance.id , "Sam" , "owner" );
		});
		// Their browser is not there while all of this happens.
		await page.goto( "about:blank" );
		const mine = await openAt( owner , own );
		const group = await run( mine , () => host.groups.create( "Club" ).then( ( { id } ) => id ) );
		await make( mine , "shared-early" );
		await share( mine , "shared-early" , [ { group , can: "read" } ] );
		await open( owner , host , "Frankie" );
		const form = card( owner , "Add to another instance" );
		await form.getByLabel( "Instance" ).selectOption( { label: "Second" } );
		await form.getByLabel( "Club" ).check();
		await form.getByRole( "button" , { name: "Add them" } ).click();
		await expect( said( owner ) ).toHaveText( "They are added." );
		await open( owner , host , "Frankie" );
		await expect( card( owner , "Second" ) ).toContainText( "Club" );

		await page.goto( host.address );
		await isOpen( page );
		await expect( page.locator( "body" ) ).toContainText( "Sam added you to another instance" );
		const theirs = await page.evaluate( async () => ( await Transport.send( "accounts.list" ) ).items.find( ( { instance } ) => instance.name === "Second" ).id );
		const frame = await openAt( page , theirs );
		// The browser of the owner gives them the key once it is open.
		await openAt( owner , own );
		await expect.poll( () => read( frame , "shared-early" ) , { timeout: 60_000 } ).toBe( "shared-early" );
	});
});
