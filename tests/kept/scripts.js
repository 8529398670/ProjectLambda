// Scripts with keys: one of the owner for one collection, one that was stopped, and one of a service
// account.
async function ask( address , key , verb , input ) {
	const answer = await fetch( `${address}/_host/api` , {
		method: "POST",
		headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` },
		body: JSON.stringify( { verb , input } ),
	});
	return answer.json();
}

// makeKeys gives the keys, and what each reads. The people of the list are there before that.
export async function makeKeys( client , address , instance ) {
	const { items: accounts } = await client.send( "accounts.list" );
	const own = [ accounts.find( ( one ) => one.instance.id === instance ).id ];
	const make = async ( more ) => ( await client.send( "api_keys.make" , { name: "A script" , ends: "never" , ...more } ) );
	const { key: one } = await make( { accounts: own , collections: { notes: true , cards: false } , lambdas: [] } );
	const stopped = await make( { accounts: own } );
	await client.send( "api_keys.stop" , { id: stopped.id } );
	const { id: service } = await client.send( "service_accounts.make" , { instance , name: "A robot" , role: "user" } );
	const { key: robot } = await make( { service } );
	const made = { one , robot , stopped: stopped.key };
	return { ...made , seen: await lookWith( address , made ) };
}

// lookWith gives what each key gets.
export async function lookWith( address , { one , robot , stopped } ) {
	const seen = {};
	for ( const [ name , key ] of Object.entries( { one , robot , stopped } ) ) {
		const me = await ask( address , key , "people.me" , {} );
		const cards = await ask( address , key , "docs.get" , { collection: "cards" , id: "readable-one" } );
		const written = await ask( address , key , "docs.delete" , { collection: "cards" , id: "nothing" } );
		seen[ name ] = { me: me.result?.id ?? me.error.code , title: cards.result?.data?.title ?? cards.error.code , write: written.error?.code ?? "" };
	}
	return seen;
}
