// A small service where people sign in, as they do at the large ones. It has a page that asks, and
// gives out tokens.
import { createHash , randomBytes } from "node:crypto";

const codes = new Map();
const renews = new Set();

export const servicesOf = ( address ) => `services:
  mail:
    name: Example Mail
    hosts: [api.mail.example.org]
    sign_in: ${address}/go
    tokens: ${address}/tokens
    revoke: ${address}/revoke
    client_id: test-client
    client_secret: test-secret
  letters:
    name: Letters
    hosts: [api.letters.example.org]
    get_it_at: https://letters.example.org/keys
`;

const digest = ( text ) => createHash( "sha256" ).update( text ).digest( "base64url" );

// page asks the person, with a link for each answer that they can give.
function page( asked ) {
	const link = ( name , scope ) => {
		const back = new URL( asked.get( "redirect_uri" ) );
		back.searchParams.set( "state" , asked.get( "state" ) );
		if ( scope ) {
			const code = randomBytes( 12 ).toString( "base64url" );
			codes.set( code , { scope , challenge: asked.get( "code_challenge" ) } );
			back.searchParams.set( "code" , code );
		} else back.searchParams.set( "error" , "access_denied" );
		return `<p><a href="${back.href.replaceAll( "&" , "&amp;" )}">${name}</a></p>`;
	};
	const [ first ] = asked.get( "scope" ).split( " " );
	return `<!doctype html><title>Example Mail</title>${link( "All" , asked.get( "scope" ) )}${link( "Less" , first )}${link( "Nothing" , "" )}`;
}

function tokens( given ) {
	const isOurs = given.get( "client_id" ) === "test-client" && given.get( "client_secret" ) === "test-secret";
	const code = codes.get( given.get( "code" ) );
	codes.delete( given.get( "code" ) );
	const isGood = code ? digest( given.get( "code_verifier" ) ) === code.challenge : renews.delete( given.get( "refresh_token" ) );
	if ( !isOurs || !isGood ) return [ 400 , { error: "invalid_grant" } ];
	const renew = randomBytes( 12 ).toString( "base64url" );
	renews.add( renew );
	return [ 200 , { access_token: `token-${renew}` , refresh_token: renew , expires_in: 3600 , ...code && { scope: code.scope } } ];
}

// answer gives whether the request was for the service.
export async function answerService( request , answer ) {
	const { pathname , searchParams } = new URL( request.url , "http://service" );
	if ( pathname === "/go" ) {
		answer.setHeader( "Content-Type" , "text/html" );
		answer.end( page( searchParams ) );
		return true;
	}
	if ( ![ "/tokens" , "/revoke" ].includes( pathname ) ) return false;
	let body = "";
	for await ( const part of request ) body += part;
	const [ status , said ] = pathname === "/tokens" ? tokens( new URLSearchParams( body ) ) : [ 200 , {} ];
	answer.writeHead( status , { "Content-Type": "application/json" } );
	answer.end( JSON.stringify( said ) );
	return true;
}
