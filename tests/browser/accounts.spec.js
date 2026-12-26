// Several accounts of the owner, in two instances.
import { another , expect , frameOf , isOpen , signIn , test } from "./fixtures.js";

const account = ( page , name ) => page.locator( "#home-apps" ).getByRole( "button" , { name: `Test as ${name}` } );
const nameIn = ( page ) => page.evaluate( () => Page.current?.me.name );
const isIn = ( page , name ) => expect.poll( () => nameIn( page ) ).toBe( name );

// ask uses a verb as the page that is open would.
const ask = ( page , verb , input ) => page.evaluate( async ( [ verb , input ] ) => {
	const answer = await Page.answer( Page.current , { verb , input } );
	return answer.error?.code ?? answer.result;
} , [ verb , input ] );

// saveCard saves one as the page would, after the owner allows it if it has to be asked.
async function saveCard( page , id , title ) {
	const saved = ask( page , "docs.create" , { collection: "cards" , id , data: { title } } );
	expect( ( await saved ).id ).toBe( id );
}

// makeThree adds an account at home, and an instance with the app and another account.
async function makeThree( page , host ) {
	await page.evaluate( async () => {
		const { items } = await Transport.send( "collections.all" );
		const { id , instance , text } = items.find( ( { name } ) => name === "cards" );
		await Transport.send( "collections.save" , { id , instance: instance.id , base: text , text: `${text}\nname_field: title\n` } );
	} );
	await page.goto( `${host.address}/_host/instances` );
	await page.getByRole( "button" , { name: "Home" } ).click();
	const form = page.locator( "form" ).filter( { hasText: "Add an account" } );
	await form.getByLabel( "Name" ).fill( "Play" );
	await form.getByRole( "button" , { name: "Add an account" } ).click();
	await expect( page.locator( "#manage-said" ) ).toContainText( "The account is there." );
	await page.getByRole( "button" , { name: "Add an instance" } ).click();
	await page.locator( "#manage-body" ).getByLabel( "Name" , { exact: true } ).fill( "Lab" );
	await page.getByLabel( "Settings to start with" ).selectOption( { label: "Home" } );
	await page.getByRole( "button" , { name: "Add an instance" } ).click();
	await expect( page.locator( "#manage-said" ) ).toContainText( "The instance is there." );
	await page.goto( host.address );
	await isOpen( page );
}

test.use( { isAlone: true } );
test.describe.configure( { mode: "serial" } );

test( "each tab keeps its account, and nothing of one is in another" , async ( { owner: page , host , context } ) => {
	await makeThree( page , host );
	await expect( page.locator( "#home-apps" ).getByRole( "button" , { name: /^Test as / } ) ).toHaveCount( 3 );
	await account( page , "Play · Home" ).click();
	await isIn( page , "Play" );
	expect( new URL( page.url() ).pathname ).toBe( "/test/~home" );
	await saveCard( page , "of-play" , "Garden of Play" );

	const other = await context.newPage();
	await other.goto( host.address );
	await isOpen( other );
	await account( other , "Sam · Lab" ).click();
	await isIn( other , "Sam" );
	expect( new URL( other.url() ).pathname ).toBe( "/test/~lab" );
	await saveCard( other , "of-lab" , "Garden of the lab" );

	// Both load again, and each is where it was.
	await Promise.all( [ page.reload() , other.reload() ] );
	await isIn( page , "Play" );
	await isIn( other , "Sam" );
	const idsIn = async ( page ) => ( await ask( page , "docs.list" , { collection: "cards" } ) ).items.map( ( { id } ) => id );
	expect( await idsIn( page ) ).toEqual( [ "of-play" ] );
	expect( await idsIn( other ) ).toEqual( [ "of-lab" ] );

	// The first account has the same collection as Play, and the browser keeps them apart.
	await page.locator( "#bar-menu" ).click();
	await page.locator( "#bar-accounts" ).getByRole( "menuitem" , { name: "Sam · Home" } ).click();
	await isIn( page , "Sam" );
	expect( await idsIn( page ) ).not.toContain( "of-play" );
	await page.locator( "#bar-menu" ).click();
	await page.locator( "#bar-accounts" ).getByRole( "menuitem" , { name: "Play · Home" } ).click();
	await isIn( page , "Play" );
	expect( await idsIn( page ) ).toEqual( [ "of-play" ] );
	await other.close();
} );

test( "a file of one account is not there for another" , async ( { owner: page } ) => {
	await account( page , "Play · Home" ).click();
	const id = await ( await frameOf( page ) ).evaluate( async () => ( await host.files.put( "cards" , "of-play" , new File( [ "mine" ] , "mine.txt" , { type: "text/plain" } ) ) ).id );
	// This asks the host itself, with the key of the page that is open.
	const details = () => page.evaluate( async ( file ) => {
		const { result , error } = await Page.send( Page.current , { verb: "files.details" , input: { file } } );
		return error?.code ?? result;
	} , id );
	expect( await details() ).toMatchObject( { id } );
	for ( const name of [ "Sam · Home" , "Sam · Lab" ] ) {
		await page.locator( "#bar-menu" ).click();
		await page.locator( "#bar-accounts" ).getByRole( "menuitem" , { name } ).click();
		await isIn( page , "Sam" );
		expect( await page.evaluate( () => `Sam · ${Page.current.instance.name}` ) ).toBe( name );
		expect( await details() ).toBe( "no_file" );
	}
} );

test( "a link opens in the right account, and says so" , async ( { owner: page , host } ) => {
	await account( page , "Play · Home" ).click();
	await isIn( page , "Play" );
	await page.goto( `${host.address}/test/~lab` );
	await expect( page.locator( "#manage-said" ) ).toContainText( "This is open as Sam · Lab" );
	expect( await page.evaluate( () => Page.current.instance.name ) ).toBe( "Lab" );
} );

test( "the search looks in all accounts" , async ( { owner: page } ) => {
	await page.locator( "#home-words" ).fill( "garden" );
	await page.locator( "#home-words" ).press( "Enter" );
	const found = page.locator( "#home-found" );
	await expect( found.getByRole( "button" ) ).toHaveCount( 2 );
	await expect( found ).toContainText( "Test · Sam · Lab" );
	await page.locator( "#home-account" ).selectOption( { label: "Play · Home" } );
	await expect( found.getByRole( "button" ) ).toHaveCount( 1 );
	await found.getByRole( "button" , { name: "Garden of Play" } ).click();
	await isIn( page , "Play" );
	const frame = await ( await page.waitForSelector( "iframe" ) ).contentFrame();
	expect( await frame.evaluate( async () => { await host.ready; return host.found; } ) ).toEqual( { collection: "cards" , id: "of-play" } );
} );

test( "a new browser opens the docs of an account that was made before" , async ( { host , browser } ) => {
	await another( browser , async ( page ) => {
		await signIn( page , await host.link() );
		await account( page , "Sam · Lab" ).click();
		await isIn( page , "Sam" );
	} );
} );

test( "a removed instance comes back" , async ( { owner: page , host } ) => {
	await page.goto( `${host.address}/_host/instances` );
	await page.getByRole( "button" , { name: "Lab" } ).click();
	await expect( page.locator( "#manage-body" ) ).toContainText( "Its 1 people and 1 docs are out of reach" );
	const remove = page.locator( ".card" ).filter( { hasText: "out of reach" } ).getByRole( "button" );
	await remove.click();
	await remove.click();
	await expect( page.locator( "#manage-said" ) ).toContainText( "The instance is in the trash." );
	await page.goto( host.address );
	await expect( page.locator( "#home-apps" ).getByRole( "button" , { name: /^Test as / } ) ).toHaveCount( 2 );
	await page.goto( `${host.address}/_host/trash` );
	await page.locator( ".shell-row" ).filter( { hasText: "Instance with 1 docs" } ).getByRole( "button" , { name: "Put back" } ).click();
	await expect( page.locator( "#manage-said" ) ).toContainText( "It is back." );
	await page.goto( `${host.address}/test/~lab` );
	await expect.poll( () => page.evaluate( () => Page.current?.instance.name ) ).toBe( "Lab" );
	expect( ( await ask( page , "docs.get" , { collection: "cards" , id: "of-lab" } ) ).data.title ).toBe( "Garden of the lab" );
} );
