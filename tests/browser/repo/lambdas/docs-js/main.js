// The same as the lambda docs, for the runner of WebAssembly: it sends requests to the host, one
// after the other, and gives back the answers.
import { envelopeOf } from "./envelope.js";

export default async ( { requests } , context ) => {
	const answers = [];
	let number;
	for ( const { sleep , with_lock: needs , verb , input = {} } of requests ) {
		if ( sleep !== undefined ) {
			await new Promise( ( then ) => setTimeout( then , sleep * 1000 ) );
			continue;
		}
		if ( needs ) input[ verb.startsWith( "locks." ) ? "number" : "lock" ] = number;
		const answer = await envelopeOf( verb , input );
		answers.push( answer );
		number = answer.result?.number ?? number;
	}
	return { answers , context };
};
