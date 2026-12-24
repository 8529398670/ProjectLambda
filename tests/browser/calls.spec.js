// Requests that go again by themselves, and what a page writes in its log. Those with docs
// that the host can read are in readable.spec.js.
import { add , count , loseAnswers , report } from "./calls.js";
import { expect , frameOf , test } from "./fixtures.js";

test( "the report of a mistake has no message" , async ( { owner , browserName } ) => {
	const [ thrown , rejected ] = await report( owner );
	expect( thrown ).toEqual( {
		level: "error",
		message: "An error in the page.",
		// Safari does not say what it was.
		fields: browserName === "webkit"
			? { kind: "unknown" , file: "" , line: 0 , column: 0 }
			: { kind: "TypeError" , file: "js/broken.js" , line: 3 , column: expect.any( Number ) },
	} );
	expect( [ rejected.message , rejected.fields.kind ] ).toEqual( [ "An error in the page." , "RangeError" ] );
} );

test( "a change whose answer is lost is not made again" , async ( { owner , host } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	loseAnswers( host , 1 );
	expect( await add( frame ) ).toBe( "unreachable" );
	expect( await count( frame ) ).toBe( 1 );
} );

test( "a page writes in its log" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	expect( await frame.evaluate( () => host.log( "warn" , "Hello" , { a: 1 } ) ) ).toEqual( { kept: true } );
	expect( await frame.evaluate( () => host.log( "loud" , "Hello" ).catch( ( error ) => error.code ) ) ).toBe( "bad_input" );
} );
