// Pages whose docs the host can read, which the owner has signed.
import { add , count , loseAnswers , report } from "./calls.js";
import { callsOf , expect , frameOf , openBoard , test } from "./fixtures.js";
import { useAllVerbs } from "./verbs.js";

test.use( { isReadable: true } );

test( "a page calls a lambda" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	const calls = await callsOf( owner );
	const got = await frame.evaluate( async () => {
		const own = JSON.stringify( { error: { code: "key_expired" , message: "Later." , status: 409 , details: { tries: 3 } } } );
		const create = { verb: "docs.create" , input: { collection: "cards" , id: "by-lambda" , data: { title: "Milk" } } };
		const echoed = await host.call( "lambdas/echo" , { list: "todo" } );
		const nothing = await host.call( "lambdas/echo" );
		const wrote = await host.call( "lambdas/docs" , { requests: [ create ] } );
		const card = await host.docs.get( "cards" , "by-lambda" );
		await host.docs.delete( "cards" , "by-lambda" );
		const failed = await host.call( "lambdas/play" , { stdout: own } ).catch( ( error ) => error );
		const notListed = await host.call( "lambdas/not-listed" ).catch( ( error ) => error );
		return {
			inputs: [ echoed.input , nothing.input ],
			caller: echoed.context.caller.name,
			wrote: wrote.answers[ 0 ].status,
			card: card.data,
			failed: [ failed.status , failed.code , failed.source , failed.message , failed.details.tries ],
			notListed: notListed.code,
		};
	} );
	expect( got ).toEqual( {
		inputs: [ { list: "todo" } , {} ],
		caller: "Sam",
		wrote: 200,
		card: { title: "Milk" },
		failed: [ 409 , "key_expired" , "lambda" , "Later." , 3 ],
		notListed: "not_listed",
	} );
	// The code is one of the host's too, but the lambda did run, and only once.
	expect( calls.filter( ( call ) => call.input.lambda === "lambdas/play" ) ).toHaveLength( 1 );
} );

test( "every doc verb" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const calls = await callsOf( owner );
	await useAllVerbs( await frameOf( owner ) , "host-readable" );
	// The host does all of it.
	expect( calls.filter( ( { verb } ) => verb === "docs.changes" ) ).toEqual( [] );
	await expect( owner.locator( "#ask" ) ).toBeHidden();
} );

test( "the board adds, sorts and searches" , async ( { owner } ) => {
	const { frame } = await openBoard( owner , [ { title: "pears" } , { title: "Apples" , note: "for the éclairs" } ] );
	const calls = await callsOf( owner );
	const list = frame.locator( '.list[data-list="todo"]' );
	const titles = list.locator( ".face-title" );
	const field = frame.getByRole( "textbox" , { name: "Add a card to To do" } );
	await field.fill( "Milk" );
	await field.press( "Enter" );
	await expect( titles ).toHaveText( [ "pears" , "Apples" , "Milk" ] );
	await list.locator( "summary" ).click();
	await frame.getByRole( "button" , { name: "By title" } ).click();
	await expect( titles ).toHaveText( [ "Apples" , "Milk" , "pears" ] );
	const search = frame.getByRole( "textbox" , { name: "Find cards" } );
	for ( const [ text , found ] of [ [ "ECLAIR" , "Apples" ] , [ "mil" , "Milk" ] ] ) {
		await search.fill( text );
		await expect( titles ).toHaveText( [ found ] );
	}
	// The host does the search.
	expect( calls.some( ( { verb } ) => verb === "docs.query" ) ).toBe( true );
	expect( calls.some( ( { verb } ) => verb === "docs.changes" ) ).toBe( false );
} );

test( "the report of a mistake has its message, and no address of a file" , async ( { owner } ) => {
	const [ thrown , rejected ] = await report( owner );
	expect( [ thrown.message , rejected.message ] ).toEqual( [ "Milk in js/broken.js" , "Eggs" ] );
} );

test( "a change whose answer is lost goes again, and is made once" , async ( { owner , host } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	loseAnswers( host , 2 );
	expect( await add( frame ) ).toBe( "fine" );
	expect( await count( frame ) ).toBe( 1 );
} );
