// What a page learns of its jobs: what happens in one, as it happens, and what came out of a
// private one, which only this account can open.
const Jobs = {
	// How many streams one tab has open at most. The host allows a few more for one browser.
	MOST: 4,
	open: 0,
	// The jobs that this tab gave the keys of docs. What comes out of them is always sealed.
	keyed: new Set(),
	// How long to wait before a broken stream is opened again, in milliseconds.
	FIRST_WAIT: 500,
	LONGEST_WAIT: 15_000,

	// follow tells every event of a job, and gives an envelope when there will be no more. A
	// stream that breaks goes on after the last event that came.
	async follow( page , { id , after = "" } , tell , signal ) {
		if ( this.open >= this.MOST ) {
			return Transport.failed( 429 , "too_many_requests" , `One tab can follow ${this.MOST} jobs at once.` , { retry_after: 5 } );
		}
		this.open++;
		try {
			for ( let tried = 0; !signal.aborted; tried++ ) {
				const key = page.key;
				const hear = ( event ) => {
					// Only the host can have sealed it, so it is there again.
					Away.back();
					// How the stream itself is doing is not for the page.
					if ( event.kind === "end" ) return;
					[ after , tried ] = [ event.at , 0 ];
					tell( event );
				};
				const envelope = await Transport.follow( { verb: "lambdas.follow" , input: { id , after } , key } , hear , signal );
				if ( envelope.result ) break;
				if ( envelope.error.code === "key_expired" && envelope.error.source === "host" ) {
					const problem = await Page.renew( page , key );
					// The host can have stopped again in between.
					if ( problem && !this.isPassing( problem ) ) return problem;
				} else if ( !this.isPassing( envelope ) ) {
					return envelope;
				}
				await this.rest( Math.max( ( envelope.error.retry_after ?? 0 ) * 1000 , Math.min( this.FIRST_WAIT * 2 ** tried , this.LONGEST_WAIT ) * ( 0.75 + Math.random() / 2 ) ) , signal );
			}
			return { status: 200 , request_id: Transport.newId() , result: null };
		} finally {
			this.open--;
		}
	},

	// isPassing says whether it can work a moment later. Nobody has to press anything after a
	// tunnel.
	isPassing( { status , error } ) {
		return error.source === "browser" ? [ "unreachable" , "offline" ].includes( error.code ) : status === 429 || status === 503;
	},

	rest( time , signal ) {
		return new Promise( ( resolve ) => {
			const finish = () => { clearTimeout( timer ); signal.removeEventListener( "abort" , finish ); resolve(); };
			const timer = setTimeout( finish , time );
			signal.addEventListener( "abort" , finish );
		});
	},

	// result gives what came out of a job.
	async result( page , request ) {
		const envelope = await Page.send( page , request );
		if ( envelope.error ) return envelope;
		const id = String( request.input.id ).toLowerCase();
		const isOpen = envelope.result.sealed === undefined;
		if ( isOpen && !this.keyed.has( id ) ) return { ...envelope , result: envelope.result.value };
		try {
			if ( isOpen ) throw this.bad();
			const { status = 200 , ...outcome } = await this.outcomeOf( page.me.id , id , envelope.result );
			return { status , request_id: envelope.request_id , ...outcome };
		} catch ( error ) {
			return Docs.failed( page , error , true );
		}
	},

	bad() {
		return new HostError( 500 , { code: "bad_result" , message: "The host gave a result that is not right." , source: "host" } );
	},

	// outcomeOf opens what came out of a private job. It has a result or an error.
	async outcomeOf( account , id , { sealed , key_number } ) {
		const known = ( await Keys.of( account ) ).all.get( key_number );
		const key = known ?? ( await Keys.of( account , true ) ).all.get( key_number );
		try {
			const opened = Crypt.openBox( Keys.boxOf( key ) , "job.result" , [ id , account , key_number ] , Crypt.fromBase64( sealed ) );
			return JSON.parse( new TextDecoder().decode( opened ) );
		} catch {
			throw this.bad();
		}
	},
};
