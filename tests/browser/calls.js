// What the tests of requests that go again share, for both kinds of docs.
import { callsOf , expect , frameOf } from "./fixtures.js";

// report has the page make two mistakes, and gives what the shell sends about them.
export async function report( owner ) {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	const calls = await callsOf( owner );
	await frame.evaluate( async () => {
		const broken = await import( "./js/broken.js" );
		broken.fail( "Milk" );
		broken.reject( "Eggs" );
	} );
	const reports = () => calls.filter( ( { verb } ) => verb === "logs.write" ).map( ( { input } ) => input );
	await expect.poll( () => reports().length ).toBe( 2 );
	return reports().sort( ( a , b ) => ( a.fields.kind < b.fields.kind ? 1 : -1 ) );
}

// loseAnswers lets messages reach the host, and loses what it says to the next ones after
// the first few.
export function loseAnswers( host , times , after = 0 ) {
	let left = times;
	host.tunnel.meddle = async ( { path } , forward ) => {
		const answer = await forward();
		if ( path !== "/_host/sealed" || left === 0 || after-- > 0 ) return answer;
		left--;
		return { status: 502 , headers: {} , body: Buffer.from( "" ) };
	};
}

export const add = ( frame ) => frame.evaluate( () => host.docs.create( "cards" , { title: "Lost" } ).then( () => "fine" , ( error ) => error.code ) );
export const count = ( frame ) => frame.evaluate( () => host.docs.list( "cards" ).then( ( all ) => all.filter( ( doc ) => doc.data.title === "Lost" ).length ) );
