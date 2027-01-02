// A collection of a kept folder that only a lambda writes: a doc that the owner reads, one that nobody
// reads, one that was shared later, and one in the trash.
import { anew , second } from "../browser/mover.js";

const LAMBDA = "test/lambdas/docs";

// write turns a collection of an instance of its own into one that the lambda writes.
export async function write( client ) {
	const instance = await second( client , "Written" );
	const account = await client.addAccount( instance , "Reader" );
	const { items } = await client.send( "collections.all" );
	const { id , text } = items.find( ( one ) => one.instance.id === instance && one.name === "reports" );
	await client.send( "collections.save" , { id , instance , base: text , text: `name: reports\nnew_docs: {encryption: host-readable, seen_by: nobody}\nwritten_by: [${LAMBDA}]\n` } );
	const make = ( doc , more = {} ) => [ "docs.create" , { id: doc , data: { title: doc , n: 1 } , ...more } ];
	await run( client , account , [
		make( "shown" , { seen_by: [ account ] } ),
		make( "hidden" ),
		make( "later" ),
		make( "gone" , { seen_by: [ account ] } ),
		[ "docs.set" , { id: "shown" , fields: { n: 2 } } ],
		[ "docs.share" , { id: "later" , seen_by: [ account ] } ],
		[ "docs.delete" , { id: "gone" } ],
	]);
	anew( client );
	return { account , seen: await look( client , account ) };
}

async function run( client , account , asked ) {
	const page = await client.page( "/test" , account );
	const requests = asked.map( ( [ verb , input ] ) => ( { verb , input: { collection: "reports" , ...input } } ) );
	const { result , error } = await client.answer( page , { verb: "lambdas.call" , input: { lambda: "lambdas/docs" , input: { requests } } } );
	const wrong = error ?? result.answers.find( ( one ) => one.error )?.error;
	if ( wrong ) throw new Error( `the lambda that writes: ${JSON.stringify( wrong )}` );
	return result.answers.map( ( one ) => one.result );
}

async function look( client , account ) {
	const page = await client.page( "/test" , account );
	const { items } = await client.doc( page , "docs.list" , { collection: "reports" } );
	const [ hidden ] = await run( client , account , [ [ "docs.get" , { id: "hidden" } ] ] );
	const refused = await client.answer( page , { verb: "docs.get" , input: { collection: "reports" , id: "hidden" } } );
	const readable = items.map( ( { id , data , revision } ) => ( { id , data , revision } ) ).sort( ( one , other ) => one.id < other.id ? -1 : 1 );
	return JSON.parse( JSON.stringify( { readable , hidden: hidden.data , refused: refused.error?.code } ) );
}

// lookAtWritten also has the lambda write, which has to work in an old folder too.
export async function lookAtWritten( client , { account } ) {
	anew( client );
	const seen = await look( client , account );
	const later = `${Date.now()}`;
	await run( client , account , [ [ "docs.create" , { id: later , data: { title: later } } ] , [ "docs.delete" , { id: later } ] ] );
	return seen;
}
