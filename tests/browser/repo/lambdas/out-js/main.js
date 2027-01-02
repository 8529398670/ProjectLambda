// The same as the lambda out, in JavaScript: it asks other sites and gives back what each said.
const ask = async ( address ) => {
	try {
		const answer = await host.fetch( address );
		return [ answer.status , await answer.text() ];
	} catch ( failure ) {
		return [ failure.status ?? 0 , failure.message ];
	}
};

export default async ( { addresses } ) => {
	const found = [];
	for ( const address of addresses ) found.push( await ask( address ) );
	return found;
};
