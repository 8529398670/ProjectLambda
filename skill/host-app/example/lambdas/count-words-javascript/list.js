/** Gives every doc of a collection that this call can open. */
export const list = async ( collection ) => {
	const docs = [];
	let cursor;
	do {
		const part = await host.call( "docs.list" , { collection , limit: 500 , cursor } );
		docs.push( ...part.items );
		cursor = part.next;
	} while ( cursor );
	return docs;
};
