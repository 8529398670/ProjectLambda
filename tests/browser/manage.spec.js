// The settings screens, and what a page asks the shell to show.
import { readFile } from "node:fs/promises";
import { callsOf , expect , frameOf , isOpen , test } from "./fixtures.js";

const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );
const row = ( page , name ) => body( page ).locator( "button.shell-row" , { hasText: name } );

async function sure( page , name ) {
	await button( page , name ).click();
	await button( page , "Press again" ).click();
}

test( "an app is changed in a form and as text" , async ( { owner } ) => {
	await owner.locator( "#bar-manage" ).click();
	await row( owner , "/notes" ).click();
	const name = owner.getByLabel( "Name" , { exact: true } );
	const before = await name.inputValue();
	await name.fill( "Notes: all of them" );
	await owner.getByLabel( "Show it on Home" ).uncheck();
	await button( owner , "Text" ).click();
	const text = body( owner ).locator( "textarea" );
	await expect( text ).toHaveValue( /name: "Notes: all of them"/ );
	await expect( text ).toHaveValue( /listed: false/ );
	await text.fill( ( await text.inputValue() ) + "description: From the text\noffline: 1\n" );
	await button( owner , "Save" ).click();
	await expect( body( owner ).locator( ".alert-danger" ) ).toContainText( "offline is not supported yet" );
	await text.fill( ( await text.inputValue() ).replace( "offline: 1\n" , "" ) );
	await button( owner , "Form" ).click();
	await expect( owner.getByLabel( "Description" ) ).toHaveValue( "From the text" );
	await button( owner , "Save" ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "Saved." );
	await row( owner , "Notes: all of them" ).click();
	await button( owner , "Go back to the version before" ).click();
	await expect( row( owner , "/notes" ) ).toContainText( before );
	await expect( row( owner , "Notes: all of them" ) ).toHaveCount( 0 );
} );

test( "an app is added and removed" , async ( { owner } ) => {
	await owner.goto( "/_host/apps" );
	await button( owner , "Add an app" ).click();
	await owner.getByLabel( "Name" , { exact: true } ).fill( "Second" );
	await button( owner , "Save" ).click();
	await expect( body( owner ).locator( ".alert-danger" ) ).toContainText( "pages" );
	await body( owner ).getByLabel( "Page" , { exact: true } ).selectOption( "test/pages/start" );
	await button( owner , "Add" ).click();
	await owner.getByLabel( "Home" , { exact: true } ).check();
	await button( owner , "Save" ).click();
	await expect( row( owner , "Second" ) ).toBeVisible();
	await owner.goto( "/second" );
	await frameOf( owner );
	await owner.goto( "/_host/apps" );
	await row( owner , "Second" ).click();
	await sure( owner , "Remove" );
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "The app is removed." );
	await expect( row( owner , "Second" ) ).toHaveCount( 0 );
} );

test( "a collection is made, allowed and removed" , async ( { owner } ) => {
	await isOpen( owner );
	await owner.goto( "/_host/collections" );
	await button( owner , "Add a collection" ).click();
	await owner.getByLabel( "Name" , { exact: true } ).fill( "spare" );
	await owner.getByLabel( "New docs" ).selectOption( "host-readable" );
	await owner.getByLabel( "Fields to find and sort by" ).fill( "title\nsize" );
	await button( owner , "Save" ).click();
	await row( owner , "spare" ).click();
	await expect( body( owner ) ).toContainText( "0 docs" );
	await expect( body( owner ) ).toContainText( "You did not allow" );
	await button( owner , "Allow" ).click();
	await row( owner , "spare" ).click();
	await expect( body( owner ) ).toContainText( "You allowed the host" );
	await button( owner , "Take that back" ).click();
	await row( owner , "spare" ).click();
	await expect( body( owner ) ).toContainText( "You did not allow" );
	await expect( owner.getByLabel( "Fields to find and sort by" ) ).toHaveValue( "title\nsize" );
	await sure( owner , "Remove" );
	await expect( row( owner , "spare" ) ).toHaveCount( 0 );
	// One that a page uses stays.
	await row( owner , "cards" ).click();
	await sure( owner , "Remove" );
	await expect( owner.locator( "#problem" ) ).toContainText( "still use it" );
} );

test( "repos, versions, and a token that stays hidden" , async ( { owner } ) => {
	await owner.goto( "/_host/repos" );
	await row( owner , "test/lambdas/echo" ).click();
	await expect( body( owner ) ).toContainText( "Versions" );
	await expect( body( owner ).locator( ".shell-rows" ) ).toContainText( "Live." );
	await owner.goBack();
	await expect( row( owner , "test/lambdas/echo" ) ).toBeVisible();
	await button( owner , "Look for new commits" ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "Everything is up to date." );
	const calls = await callsOf( owner );
	await owner.evaluate( () => Manage.enter( () => RepoList.settings( { name: "none" , address: "https://example.com/a" , has_token: true , has_webhook_secret: false , check_every: 300 , hook: "" } ) ) );
	const token = owner.getByLabel( "Token" );
	expect( [ await token.getAttribute( "type" ) , await token.inputValue() , await token.getAttribute( "placeholder" ) ] ).toEqual( [ "password" , "" , "••••••••••••" ] );
	await button( owner , "Save" ).click();
	await expect( owner.locator( "#problem" ) ).toContainText( "no such repo" );
	// What nobody changed is not sent.
	expect( calls.filter( ( { verb } ) => verb.startsWith( "repos." ) ).map( ( { verb , input } ) => [ verb , input ] ) ).toEqual( [ [ "repos.change" , { name: "none" } ] ] );
} );

test( "logs, times and what the host uses" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await frame.evaluate( () => host.log( "warn" , "A very special line" , { a: 1 } ) );
	await frame.evaluate( () => host.call( "lambdas/echo" , { a: 1 } ) );
	await owner.goto( "/_host/logs" );
	await owner.getByLabel( "Has the words" ).fill( "SPECIAL" );
	await button( owner , "Search" ).click();
	const line = body( owner ).locator( ".shell-line" );
	await expect( line ).toHaveCount( 1 );
	await expect( line ).toContainText( "test/pages/start" );
	await button( owner , "All of this request" ).click();
	await expect( owner.getByLabel( "Request ID" ) ).toHaveValue( /^[0-9a-f-]{36}$/ );
	await expect( line ).toHaveCount( 1 );
	await button( owner , "Times of lambdas" ).click();
	await expect( body( owner ).locator( ".card" , { hasText: "test/lambdas/echo" } ) ).toContainText( "Half of the calls" );
	await button( owner , "Lines" ).click();
	await owner.goto( "/_host/usage" );
	for ( const text of [ "left of the" , "Logs" , "Checks of new versions" , "docker/run.sh" ] ) await expect( body( owner ) ).toContainText( text );
	await owner.locator( "#manage-nav a" , { hasText: "Jobs" } ).click();
	await expect( owner.locator( "#manage-heading" ) ).toHaveText( "Jobs" );
} );

test( "a private job shows its result" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await frame.evaluate( async () => {
		const { id } = await host.docs.create( "cards" , { title: "Milk" } );
		const requests = [ { verb: "docs.get" , input: { collection: "cards" , id } } ];
		const job = await host.start( "lambdas/docs" , { requests } , { docs: [ { collection: "cards" , ids: [ id ] } ] } );
		await host.result( job );
	} );
	await owner.goto( "/_host/account" );
	await owner.locator( "a" , { hasText: "Show my jobs" } ).click();
	const job = body( owner ).locator( ".shell-row" ).first();
	await expect( job ).toContainText( "Finished" );
	await job.getByRole( "button" , { name: "Result" } ).click();
	await expect( body( owner ).locator( "pre" ) ).toContainText( "Milk" );
	await owner.goBack();
	await job.getByRole( "button" , { name: "Log" } ).click();
	await expect( body( owner ).locator( "pre" ) ).toBeVisible();
} );

test( "what needs the owner is a number that leads to it" , async ( { owner } ) => {
	await expect( owner.locator( "#bar-manage" ) ).toBeVisible();
	await owner.evaluate( () => {
		const { send } = Transport;
		Transport.send = async function ( verb , input ) {
			return verb === "attention.list" ? { items: [ { kind: "release" , name: "test/lambdas/echo" , reason: "it ended with exit code 7" } ] } : send.call( this , verb , input );
		};
		return Attention.look( true );
	} );
	await expect( owner.locator( "#bar-count" ) ).toHaveText( "1" );
	await owner.locator( "#bar-attention" ).click();
	await expect( body( owner ) ).toContainText( "It ended with exit code 7." );
	await row( owner , "test/lambdas/echo" ).click();
	await expect( owner ).toHaveURL( "/_host/repos" );
} );

test( "dialogs have the name of the app" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	const [ heading , yes , no , field ] = [ "#ask-heading" , "#ask-yes" , "#ask-no" , "#ask-input" ].map( ( id ) => owner.locator( id ) );
	const ask = ( work , input ) => frame.evaluate( work , input );
	let answer = ask( () => host.say( "Hello\n<b>you</b>" , { heading: "My account" , app: "Lambda" } ) );
	await expect( heading ).toHaveText( "Test" );
	await expect( owner.locator( "#ask-text" ) ).toHaveText( "Hello\n<b>you</b>" );
	await expect( no ).toBeHidden();
	await yes.click();
	await answer;
	answer = ask( () => host.ask( "Sure?" , { yes: "Delete" } ) );
	await expect( yes ).toHaveText( "Delete" );
	await expect( heading ).toHaveText( "Test" );
	await no.click();
	expect( await answer ).toBe( false );
	answer = ask( () => host.askText( "Name" , { value: "Old" } ) );
	await expect( field ).toHaveValue( "Old" );
	await field.fill( "New" );
	await expect( yes ).toBeEnabled();
	await field.press( "Enter" );
	expect( await answer ).toBe( "New" );
	answer = ask( () => host.askText( "Name" ) );
	await expect( no ).toBeEnabled();
	await no.click();
	expect( await answer ).toBe( null );
	const codes = await ask( () => Promise.all( [ host.say( "a".repeat( 2001 ) ) , host.say() , host.ask( "a" , { yes: "a".repeat( 31 ) } ) ].map( ( one ) => one.catch( ( error ) => error.code ) ) ) );
	expect( codes ).toEqual( [ "bad_input" , "bad_input" , "bad_input" ] );

	// Those that wait go with the page.
	await ask( () => { for ( let count = 0; count < 3; count++ ) host.say( "Again" ).catch( () => {} ); } );
	await expect( owner.locator( "#ask" ) ).toBeVisible();
	await owner.evaluate( () => { history.pushState( null , "" , "/" ); return Shell.open(); } );
	await owner.locator( ".shell-app" ).first().waitFor();
	await expect( owner.locator( "#ask" ) ).toBeHidden();
} );

test( "a page saves files" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	// Nobody has pressed anything for a while, so the shell asks.
	await owner.evaluate( () => { Object.defineProperty( navigator , "userActivation" , { value: { isActive: false } , configurable: true } ); } );
	const saved = frame.evaluate( () => host.saveFile( new Blob( [ "one" ] , { type: "text/plain" } ) , "one.txt" ) );
	await expect( owner.locator( "#ask-text" ) ).toContainText( "one.txt" );
	const [ first ] = await Promise.all( [ owner.waitForEvent( "download" ) , owner.locator( "#ask-yes" ).click() ] );
	expect( [ first.suggestedFilename() , await readFile( await first.path() , "utf8" ) , await saved ] ).toEqual( [ "one.txt" , "one" , true ] );
	await owner.evaluate( () => { delete navigator.userActivation; } );
	await frame.evaluate( async () => {
		const { id } = await host.docs.create( "cards" , { title: "Paper" } );
		const file = await host.files.put( "cards" , id , new File( [ "two" ] , "two.txt" , { type: "text/plain" } ) );
		const button = document.createElement( "button" );
		button.id = "save-it";
		button.textContent = "Save it";
		button.addEventListener( "click" , async () => { button.dataset.saved = await host.saveFile( file.id ); } );
		document.body.prepend( button );
	} );
	const [ second ] = await Promise.all( [ owner.waitForEvent( "download" ) , frame.locator( "#save-it" ).click() ] );
	expect( [ second.suggestedFilename() , await readFile( await second.path() , "utf8" ) ] ).toEqual( [ "two.txt" , "two" ] );
	await expect( frame.locator( "#save-it" ) ).toHaveAttribute( "data-saved" , "true" );
	const wrong = await frame.evaluate( () => host.saveFile( new Blob( [ "" ] ) , "../a" ).catch( ( error ) => error.code ) );
	expect( wrong ).toBe( "bad_input" );
} );
