// Everything that talks to the host. The rest of the lambda never sees how.

// Failure is an error for the caller, in the form that the host takes.
export class Failure extends Error {
	constructor( { status , code , message , details } ) {
		super( message );
		this.error = { status , code , message , ...details && { details } };
	}
}

export class Host {
	constructor( context ) {
		this.context = context;
	}

	// send uses a verb of the host and gives its result.
	async send( verb , input ) {
		const { address , key , request_id , action_id } = this.context;
		const answer = await fetch( address , {
			method: "POST",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify( { verb , input , key , request_id , action_id } ),
		} );
		const envelope = await answer.json();
		if ( envelope.error ) throw new Failure( { ...envelope.error , status: envelope.status } );
		return envelope.result;
	}

	// list gives every doc of a collection that this call can open.
	async list( collection ) {
		const docs = [];
		let cursor;
		do {
			const part = await this.send( "docs.list" , { collection , limit: 500 , cursor } );
			docs.push( ...part.items );
			cursor = part.next;
		} while ( cursor );
		return docs;
	}
}
