// Connecting Claude on the screen, and what it can then do with docs that only devices can read.
import { expect , fromMenu , test } from "./fixtures.js";
import { listed , make , openApp , read } from "./share.js";

// Its people and keys are not those of the other files.
test.use( { isAlone: "claude" } );

const body = ( page ) => page.locator( "#manage-body" );
const field = ( page , name ) => body( page ).getByLabel( name , { exact: true } );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );

// connected fills in the form that is open, and gives what it says for Claude.
async function connected( page , name ) {
	await field( page , "Name" ).fill( name );
	await body( page ).locator( "form" ).getByRole( "button" , { name: "Connect Claude" } ).click();
	await field( page , "Address of the connector" ).waitFor();
	await expect( body( page ) ).not.toContainText( "This browser cannot open your docs yet" );
	const said = await Promise.all( [ "Address of the connector" , "Name of the header" , "Value of the header" , "For Claude Code" ].map( ( one ) => field( page , one ).inputValue() ) );
	expect( said[ 3 ] ).toContain( `${said[ 0 ]} --header "${said[ 1 ]}: ${said[ 2 ]}"` );
	return new Claude( ...said );
}

// Claude does what a client of the protocol does, with what the screen said.
class Claude {
	constructor( address , header , value ) {
		Object.assign( this , { address , headers: { [ header ]: value } } );
	}

	async ask( method , params = {} ) {
		const about = { "io.modelcontextprotocol/protocolVersion": "2026-07-28" , "io.modelcontextprotocol/clientCapabilities": {} };
		const answer = await fetch( this.address , {
			method: "POST",
			headers: { ...this.headers , "Content-Type": "application/json" , "MCP-Protocol-Version": "2026-07-28" , "Mcp-Method": method , ...params.name ? { "Mcp-Name": params.name } : {} },
			body: JSON.stringify( { jsonrpc: "2.0" , id: 1 , method , params: { ...params , _meta: about } } ),
		});
		const said = await answer.json();
		return said.result ?? { status: answer.status , ...said.error };
	}

	async use( name , input = {} ) {
		const { content , isError } = await this.ask( "tools/call" , { name , arguments: input } );
		return isError ? content[ 0 ].text : JSON.parse( content[ 0 ].text );
	}

	async names() {
		return ( await this.ask( "tools/list" ) ).tools.map( ( { name } ) => name );
	}
}

test( "Claude is connected to an app from its bar, and works with its docs" , async ( { owner , host } ) => {
	let frame = await openApp( owner , host );
	await make( frame , "one" );
	await fromMenu( owner , "#bar-claude" );
	const claude = await connected( owner , "Laptop" );
	expect( claude.address ).toBe( `${host.address}/_host/mcp/test` );

	const cards = { collection: "cards" };
	expect( ( await claude.use( "list_docs" , cards ) ).items.map( ( { data } ) => data.title ) ).toEqual( [ "one" ] );
	await claude.use( "create_docs" , { ...cards , docs: [ { id: "two" , data: { title: "Milk" , lines: [] } } ] } );
	const found = await claude.use( "query_docs" , { ...cards , where: { field: "title" , op: "is" , value: "Milk" } } );
	expect( found.items.map( ( { id } ) => id ) ).toEqual( [ "two" ] );
	await claude.use( "change_docs" , { ...cards , changes: [ { id: "two" , set: { title: "Oat milk" } , base_revision: found.items[ 0 ].revision } ] } );

	frame = await openApp( owner , host );
	expect( await read( frame , "two" ) ).toBe( "Oat milk" );
	// A lambda that Claude calls can add one too, and opens none.
	const requests = [ { verb: "docs.create" , input: { ...cards , id: "by-lambda" , data: { title: "Bread" , lines: [] } } } , { verb: "docs.get" , input: { ...cards , id: "one" } } , { verb: "docs.delete" , input: { ...cards , id: "one" } } ];
	const { answers } = await claude.use( "docs" , { input: { requests } } );
	expect( answers.map( ( { error } ) => Boolean( error ) ) ).toEqual( [ false , true , true ] );
	await expect.poll( () => read( frame , "by-lambda" ) ).toBe( "Bread" );
	await claude.use( "delete_docs" , { ...cards , ids: [ "by-lambda" ] } );
	// The history has the name, and one press takes it back.
	await fromMenu( owner , "#bar-history" );
	await expect( owner.locator( "#history-list, #history" ).first() ).toContainText( "Claude · Laptop" );
	await claude.use( "delete_docs" , { ...cards , ids: [ "two" ] } );
	frame = await openApp( owner , host );
	expect( await listed( frame ) ).toEqual( [ "one" ] );

	await owner.goto( `${host.address}/_host/keys` );
	const row = body( owner ).locator( ".shell-row" , { hasText: "Laptop" } );
	await expect( row ).toContainText( "For Claude" );
	await expect( row ).toContainText( "if Claude does not use it before" );
	await row.getByRole( "button" , { name: "Stop it" , exact: true } ).click();
	await row.getByRole( "button" , { name: "Press again" } ).click();
	await expect( owner.locator( "#manage-said" ) ).toContainText( "The key is stopped." );
	expect( ( await claude.ask( "tools/list" ) ).status ).toBe( 401 );
});

test( "what is not ticked is not there" , async ( { owner , host } ) => {
	await owner.goto( `${host.address}/_host/keys` );
	await button( owner , "Connect Claude" ).click();
	await field( owner , "What it is for" ).selectOption( "app" );
	await field( owner , "App" ).selectOption( { label: "Test" } );
	await field( owner , "What it can open" ).selectOption( "ticked" );
	await field( owner , "reports" ).selectOption( "read" );
	const claude = await connected( owner , "Reader" );
	expect( await claude.names() ).toEqual( [ "list_docs" , "query_docs" , "get_docs" , "read_file" ] );
	expect( JSON.stringify( await claude.ask( "tools/list" ) ) ).not.toContain( '"cards"' );
	expect( await claude.use( "list_docs" , { collection: "cards" } ) ).toContain( "bad_input" );
});

test( "one for everything has the apps that were left in it, and looks after the host if it may" , async ( { owner , host } ) => {
	const frame = await openApp( owner , host );
	await make( frame , "three" );
	const open = async () => {
		await owner.goto( `${host.address}/_host/keys` );
		await button( owner , "Connect Claude" ).click();
	};
	await open();
	const all = await connected( owner , "All of it" );
	expect( all.address ).toBe( `${host.address}/_host/mcp` );
	const apps = ( await all.use( "list_apps" ) ).items.map( ( { app } ) => app );
	expect( apps ).toContain( "test" );
	expect( ( await all.use( "list_docs" , { app: "test" , collection: "cards" } ) ).items.map( ( { id } ) => id ) ).toContain( "three" );
	expect( await all.names() ).not.toContain( "list_people" );

	await open();
	await field( owner , "Test" ).uncheck();
	await field( owner , "Claude may look after this host" ).check();
	const some = await connected( owner , "Some of it" );
	expect( ( await some.use( "list_apps" ) ).items.map( ( { app } ) => app ) ).toEqual( apps.filter( ( one ) => one !== "test" ) );
	expect( await some.names() ).toContain( "change_settings" );
	expect( ( await some.use( "read_settings" , { of: "app" } ) ).items.map( ( { name } ) => name ) ).toContain( "test" );
});
