// Incoming webhooks and lambdas that only add: what a person allows on the screen, what comes in, and
// what a browser takes of that.
import { expect , test } from "./fixtures.js";
import { listed , make , openApp , read } from "./share.js";

// Its people and keys are not those of the other files.
test.use( { isAlone: "hooks" } );

const body = ( page ) => page.locator( "#manage-body" );
const add = ( id , title ) => ( { verb: "docs.create" , input: { collection: "cards" , id , data: { title } } } );

// hookFor makes one on the screen, and gives its address.
async function hookFor( page , host , name , { can , waits = false } ) {
	await page.goto( `${host.address}/_host/people` );
	await body( page ).getByRole( "button" , { name: "Add an incoming webhook" } ).click();
	await body( page ).getByLabel( "Name" , { exact: true } ).fill( name );
	await body( page ).getByLabel( "App" , { exact: true } ).selectOption( { label: "Test" } );
	await body( page ).getByLabel( "What runs" ).selectOption( "test/lambdas/hook" );
	await body( page ).getByLabel( "cards" , { exact: true } ).selectOption( { label: can } );
	if ( waits ) await body( page ).getByLabel( "The other service waits" ).check();
	await body( page ).getByRole( "button" , { name: "Save" } ).click();
	const field = body( page ).getByLabel( "Address" , { exact: true } );
	await expect( field ).toHaveValue( /\/_host\/hooks\/in\// );
	return field.inputValue();
}

async function send( address , ...steps ) {
	const answer = await fetch( address , { method: "POST" , body: JSON.stringify( { steps } ) } );
	const text = await answer.text();
	return { status: answer.status , answers: answer.ok ? JSON.parse( text ).answers.map( ( { result , error } ) => error?.code ?? result ) : null };
}

const rowOf = async ( page , host , name ) => {
	await page.goto( `${host.address}/_host/people` );
	return body( page ).locator( ".shell-row" , { hasText: name } );
};

test( "a webhook adds a doc that only devices can read" , async ( { owner , host } ) => {
	let frame = await openApp( owner , host );
	await make( frame , "there" );
	const address = await hookFor( owner , host , "mail" , { can: "Only add" , waits: true } );
	const { status , answers } = await send( address , add( "letter" , "from outside" ) , add( "there" , "no" ) , { verb: "docs.get" , input: { collection: "cards" , id: "letter" } } , { verb: "docs.list" , input: { collection: "cards" } } , { verb: "docs.set" , input: { collection: "cards" , id: "letter" , fields: { title: "no" } } } );
	expect( status ).toBe( 200 );
	expect( answers.slice( 0 , 2 ).map( ( { revision } ) => revision ) ).toEqual( [ 1 , 1 ] );
	expect( answers.slice( 2 ) ).toEqual( [ "not_allowed" , "not_allowed" , "not_allowed" ] );
	frame = await openApp( owner , host );
	expect( await listed( frame ) ).toEqual( [ "letter" , "there" ] );
	expect( [ await read( frame , "letter" ) , await read( frame , "there" ) ] ).toEqual( [ "from outside" , "there" ] );
	// A page goes on with it as with any other.
	await frame.evaluate( () => host.docs.set( "cards" , "letter" , { title: "changed" } ) );
	expect( await read( frame , "letter" ) ).toBe( "changed" );

	// Once it is gone, a browser signs what it added again, and nothing comes in any more.
	expect( ( await send( address , add( "second" , "second" ) ) ).status ).toBe( 200 );
	const row = await rowOf( owner , host , "mail" );
	await expect( row ).toContainText( "Last used" );
	await row.getByRole( "button" , { name: "Remove" } ).click();
	await row.getByRole( "button" , { name: "Press again" } ).click();
	await expect( row ).toHaveCount( 0 );
	expect( ( await send( address , add( "third" , "third" ) ) ).status ).toBe( 404 );
	frame = await openApp( owner , host );
	await owner.evaluate( () => Granting.keepUp( Page.current , {} ) );
	expect( await read( frame , "second" ) ).toBe( "second" );
	const left = await owner.evaluate( async () => {
		const collection = Docs.collection( Page.current , { collection: "cards" } );
		await Docs.sync( Page.current , collection );
		const { sealed , revision } = Docs.copy( Page.current , collection ).find( "second" ).item;
		const { ended , rights } = await Docs.ask( Page.current , "rights.read" , {} );
		return { byRight: Boolean( sealed.right ) , revision , ended: ended.length , rights: rights.length };
	});
	expect( left ).toEqual( { byRight: false , revision: 2 , ended: 0 , rights: 0 } );
});

test( "what nobody allowed adds nothing" , async ( { owner , host } ) => {
	// The browser breaks off after the webhook is saved.
	await owner.goto( `${host.address}/_host/people` );
	await owner.evaluate( () => { Granting.allow = () => { globalThis.isCutOff = true; return Promise.reject( new Error( "cut off" ) ); }; } );
	await body( owner ).getByRole( "button" , { name: "Add an incoming webhook" } ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "half" );
	await body( owner ).getByLabel( "App" , { exact: true } ).selectOption( { label: "Test" } );
	await body( owner ).getByLabel( "What runs" ).selectOption( "test/lambdas/hook" );
	await body( owner ).getByLabel( "cards" , { exact: true } ).selectOption( { label: "Only add" } );
	await body( owner ).getByLabel( "The other service waits" ).check();
	await body( owner ).getByRole( "button" , { name: "Save" } ).click();
	await owner.waitForFunction( () => globalThis.isCutOff );
	const row = await rowOf( owner , host , "half" );
	await expect( row ).toContainText( "It cannot add anything until you allow it" );
	await row.getByRole( "button" , { name: "Address" , exact: true } ).click();
	const address = await body( owner ).getByLabel( "Address" , { exact: true } ).inputValue();
	expect( ( await send( address , add( "early" , "early" ) ) ).answers ).toEqual( [ "not_allowed" ] );
	const again = await rowOf( owner , host , "half" );
	await again.getByRole( "button" , { name: "Allow" } ).click();
	await expect( owner.locator( "#ask" ) ).toContainText( "test/lambdas/hook will be able to add docs to cards" );
	await owner.locator( "#ask-yes" ).click();
	await expect( again ).not.toContainText( "It cannot add anything" );
	expect( ( await send( address , add( "late" , "late" ) ) ).answers ).toMatchObject( [ { id: "late" } ] );
	const frame = await openApp( owner , host );
	expect( await read( frame , "late" ) ).toBe( "late" );
	expect( await listed( frame ) ).not.toContain( "early" );
});

test( "a schedule adds a doc that only devices can read" , async ( { owner , host } ) => {
	await owner.goto( `${host.address}/_host/jobs` );
	await body( owner ).getByRole( "button" , { name: "Add a schedule" } ).click();
	await body( owner ).getByLabel( "Name" , { exact: true } ).fill( "Daily" );
	await body( owner ).getByLabel( "App" , { exact: true } ).selectOption( { label: "Test" } );
	await body( owner ).getByLabel( "What runs" ).selectOption( "test/lambdas/docs" );
	await body( owner ).getByLabel( "cards" , { exact: true } ).selectOption( { label: "Only add" } );
	await body( owner ).getByText( "More" , { exact: true } ).click();
	await body( owner ).getByLabel( "Input" ).fill( JSON.stringify( { requests: [ add( "daily" , "by itself" ) ] } ) );
	await body( owner ).getByRole( "button" , { name: "Save" } ).click();
	const row = body( owner ).locator( ".card" ).first().locator( ".shell-row" , { hasText: "Daily" } );
	await expect( row ).not.toContainText( "It cannot add anything" );
	await row.getByRole( "button" , { name: "Run now" } ).click();
	const frame = await openApp( owner , host );
	await expect.poll( () => listed( frame ) , { timeout: 20_000 } ).toContain( "daily" );
	expect( await read( frame , "daily" ) ).toBe( "by itself" );
});

test( "a browser takes only what was added with the right" , async ( { owner , host } ) => {
	const address = await hookFor( owner , host , "sure" , { can: "Only add" , waits: true } );
	await send( address , add( "sure" , "sure" ) );
	await openApp( owner , host );
	const found = await owner.evaluate( async () => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Docs.sync( page , collection );
		const copy = Docs.copy( page , collection );
		const { item } = copy.find( "sure" );
		const id = item.sealed.right;
		const { rights , rights_lists: lists } = await Docs.ask( page , "docs.changes" , { collection: "cards" , after: "" } );
		const { signer } = copy.keys.all.get( copy.keys.newest );
		const signAs = async ( key , label , text ) => ( { text , key_number: copy.keys.newest , signature: Crypt.base64( await Crypt.sign( key , label , [ text ] ) ) } );
		const takes = ( given , more = item , isOld = false ) => copy.isSigned( more , copy.proofsOf( given ) , isOld );
		const right = JSON.parse( rights[ id ].text );
		const list = JSON.parse( lists[ page.me.id ].text );
		// The host has the key of the lambda, and so it can sign whatever it likes with one of these.
		const lambda = await Crypt.signer( Crypt.random( 32 ) );
		const mine = JSON.stringify( { ...right , sign: Crypt.base64( lambda.publicKey ) } );
		const other = JSON.stringify( { ...right , sign: Crypt.base64( lambda.publicKey ) , collections: { [ page.me.id ]: "add" } } );
		const listOf = ( number , all ) => signAs( signer , "account.rights" , JSON.stringify( { account: page.me.id , number: list.number + number , previous: Crypt.hashText( "x" ) , rights: all } ) );
		const signed = async ( item ) => ( { ...item , sealed: { ...item.sealed , signature: Crypt.base64( await Crypt.sign( lambda.key , "doc.change" , copy.fields( item , item.sealed , Crypt.fromBase64( item.sealed.key ) , Crypt.fromBase64( item.sealed.body ) ) ) ) } } );
		const said = { kind: right.kind , usual: await takes( { rights , rights_lists: lists } ) };
		const given = { rights: { [ id ]: await signAs( signer , "account.right" , mine ) } , rights_lists: { [ page.me.id ]: await listOf( 1 , { [ id ]: Crypt.hashText( mine ) } ) } };
		said.added = await takes( given , await signed( item ) );
		said.changed = await takes( given , await signed( { ...item , revision: 2 } ) );
		said.deleted = await takes( given , await signed( { ...item , deleted: true } ) );
		// Another doc in place of the one that was added in that call.
		said.otherId = await takes( given , await signed( { ...item , id: "other" } ) );
		said.otherCall = await takes( given , await signed( { ...item , sealed: { ...item.sealed , action: Transport.newId() } } ) );
		const elsewhere = { rights: { [ id ]: await signAs( signer , "account.right" , other ) } , rights_lists: { [ page.me.id ]: await listOf( 2 , { [ id ]: Crypt.hashText( other ) } ) } };
		said.otherCollection = await takes( elsewhere , await signed( item ) );
		const stopped = { ...given , rights_lists: { [ page.me.id ]: await listOf( 3 , {} ) } };
		said.stopped = await takes( stopped , await signed( item ) );
		said.oldState = await takes( stopped , await signed( item ) , true );
		return said;
	});
	expect( found ).toEqual( { kind: "lambda" , usual: true , added: true , changed: false , deleted: false , otherId: false , otherCall: false , otherCollection: false , stopped: false , oldState: true } );
});

// Last, because it changes what the owner picked.
test( "a webhook adds at once where the host can open the docs" , async ( { owner , host } ) => {
	await host.client.pick( { host: { level: "convenient" } } );
	try {
		// No page of the app was open since then, so the host has no keys yet.
		const address = await hookFor( owner , host , "open" , { can: "Only add" , waits: true } );
		const { status , answers } = await send( address , add( "soon" , "at once" ) );
		expect( status ).toBe( 200 );
		expect( answers ).toMatchObject( [ { id: "soon" , revision: 1 } ] );
		const frame = await openApp( owner , host );
		expect( await read( frame , "soon" ) ).toBe( "at once" );
	} finally { await host.client.pick( { host: { level: "balanced" } } ); }
});
