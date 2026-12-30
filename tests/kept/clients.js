// An app that runs elsewhere and has a key, and a key for another service that an app can use.
import { writeFile } from "node:fs/promises";
import path from "node:path";
import { pathToFileURL } from "node:url";

const APP = `name: Clients
slug: clients
icon: check
instances: [home]
pages: {/: test/pages/start}
clients:
  program: {origins: [program], collections: {cards: write}, lambdas: [test/lambdas/echo]}
`;

// letIn does what the owner's screen does after a yes, and gives the key that the client then has.
export async function letIn( host , client ) {
	const app = path.join( host.folder , "clients.yaml" );
	await writeFile( app , APP );
	await host.command( "add-app" , app );
	const place = path.join( host.folder , "script.mjs" );
	await writeFile( place , await host.command( "script-library" ) );
	const library = await import( pathToFileURL( place ) );
	const asked = await library.ask( { address: host.address , app: "clients" , client: "program" } );
	const waiting = asked.key();
	const [ id , proof ] = new URL( asked.link ).hash.slice( 1 ).split( "." );
	const seen = await client.send( "clients.look" , { id } );
	const { me } = await client.page( "/clients" );
	const made = await client.send( "api_keys.make" , { client: id , accounts: [ me.id ] , collections: { cards: true } } );
	const inside = { address: host.address , fingerprint: Crypt.fingerprint( client.Transport.hostKey() ) , key: made.key , proof };
	const sealed = Crypt.sealBox( Crypt.fromBase64( seen.public ) , "client.key" , [ id ] , Crypt.utf8( JSON.stringify( inside ) ) );
	await client.send( "clients.give" , { id , sealed: Crypt.base64( sealed ) } );
	const { key } = await waiting;
	const { app: { id: test } , me: { id: account } } = await client.page( "/test" );
	const { items } = await client.send( "connected.list" );
	const { fields } = items.find( ( one ) => one.service === "letters" && one.account === account );
	const values = Object.fromEntries( fields.map( ( { field } ) => [ field , "test-key" ] ) );
	await client.send( "connected.save_key" , { account , service: "letters" , values , app: test } );
	return { key , seen: await lookAtClients( host.address , client , key ) };
}

// lookAtClients gives what the client reaches, and what is connected.
export async function lookAtClients( address , client , key ) {
	const answer = await fetch( `${address}/_host/api` , {
		method: "POST",
		headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` },
		body: JSON.stringify( { verb: "people.me" , input: {} } ),
	});
	const { result , error } = await answer.json();
	const { items } = await client.send( "connected.list" );
	const connected = items.filter( ( { at } ) => at ).map( ( { service , account , kind , at , apps } ) => ( { service , account , kind , at , apps } ) );
	return { me: result?.id ?? error.code , connected };
}
