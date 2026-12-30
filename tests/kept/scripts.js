// Scripts with keys: one of the owner for one collection, one that was stopped, one of a service
// account, and one that opens end-to-end docs. And a connector for Claude.
async function ask( address , key , verb , input ) {
	const answer = await fetch( `${address}/_host/api` , {
		method: "POST",
		headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` },
		body: JSON.stringify( { verb , input } ),
	});
	return answer.json();
}

// grant makes a key that opens end-to-end docs and changes two, while the host opens none by itself.
export async function grant( client , address , page ) {
	const { key } = await client.send( "api_keys.make" , { name: "A script for sealed docs" , ends: "never" , accounts: [ page.me.id ] , collections: { cards: true } , lambdas: [] } );
	await client.Granting.grantOn( page , key , { cards: true } , false );
	for ( const [ verb , input ] of [ [ "docs.create" , { id: "by-key" , data: { title: "Of a script" } } ] , [ "docs.set" , { id: "sealed-one" , fields: { script: "was here" } } ] ] ) {
		const { error } = await ask( address , key , verb , { collection: "cards" , ...input } );
		if ( error ) throw new Error( error.message );
	}
	// Another one deletes a doc and is stopped, so the account signs that too.
	const sweeper = await client.send( "api_keys.make" , { name: "It deletes" , ends: "never" , accounts: [ page.me.id ] , collections: { cards: true } , lambdas: [] } );
	await client.Granting.grantOn( page , sweeper.key , { cards: true } , false );
	for ( const [ verb , input ] of [ [ "docs.create" , { id: "swept" , data: { title: "Swept" } } ] , [ "docs.delete" , { id: "swept" } ] ] ) {
		const { error } = await ask( address , sweeper.key , verb , { collection: "cards" , ...input } );
		if ( error ) throw new Error( error.message );
	}
	await client.send( "api_keys.stop" , { id: sweeper.id } );
	if ( !await client.Granting.stopped( [ page.me.id ] , sweeper.id ) ) throw new Error( "the stopped key is still on the list" );
	return key;
}

// planWith makes a schedule with a key, which ends with it.
async function planWith( address , key ) {
	const { error } = await ask( address , key , "schedules.save" , { lambda: "test/lambdas/docs" , name: "by-key" , at: "2090-01-31T09:00:00Z" , input: { requests: [] } , collections: { notes: "read" } } );
	if ( error ) throw new Error( error.message );
}

// makeKeys gives the keys, and what each reads. The people of the list are there before that.
export async function makeKeys( client , address , instance , granted ) {
	const { items: accounts } = await client.send( "accounts.list" );
	const own = [ accounts.find( ( one ) => one.instance.id === instance ).id ];
	const make = async ( more ) => ( await client.send( "api_keys.make" , { name: "A script" , ends: "never" , ...more } ) );
	const { key: one } = await make( { accounts: own , collections: { notes: true , cards: false } , lambdas: [] } );
	const stopped = await make( { accounts: own } );
	const { key: planner } = await make( { accounts: own , collections: { notes: true } } );
	await planWith( address , planner );
	await client.send( "api_keys.stop" , { id: stopped.id } );
	const { id: service } = await client.send( "service_accounts.make" , { instance , name: "A robot" , role: "user" } );
	const { key: robot } = await make( { service } );
	const { me , app: { id: app , slug } } = await client.page( "/test" );
	const { key: claude } = await client.send( "api_keys.make" , { name: "A connector" , connector: true , accounts: [ me.id ] , app } );
	const made = { one , robot , stopped: stopped.key , granted , claude: { key: claude , slug } };
	return { ...made , seen: await lookWith( address , made ) };
}

// askAsClaude gives the title of a doc as the connector says it.
async function askAsClaude( address , { key , slug } ) {
	const answer = await fetch( `${address}/_host/mcp/${slug}` , {
		method: "POST",
		headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` },
		body: JSON.stringify( { jsonrpc: "2.0" , id: 1 , method: "tools/call" , params: { name: "get_docs" , arguments: { collection: "cards" , ids: [ "readable-one" ] } } } ),
	});
	const { result , error } = await answer.json();
	if ( error || result.isError ) throw new Error( JSON.stringify( error ?? result ) );
	return JSON.parse( result.content[ 0 ].text ).items[ 0 ].data.title;
}

// lookWith gives what each key gets.
export async function lookWith( address , { one , robot , stopped , granted , claude } ) {
	const seen = {};
	for ( const [ name , key ] of Object.entries( { one , robot , stopped , ...granted && { granted } } ) ) {
		const me = await ask( address , key , "people.me" , {} );
		const cards = await ask( address , key , "docs.get" , { collection: "cards" , id: name === "granted" ? "sealed-one" : "readable-one" } );
		const written = await ask( address , key , "docs.delete" , { collection: "cards" , id: "nothing" } );
		seen[ name ] = { me: me.result?.id ?? me.error.code , title: cards.result?.data?.title ?? cards.error.code , write: written.error?.code ?? "" };
	}
	if ( claude ) seen.claude = await askAsClaude( address , claude );
	return seen;
}
