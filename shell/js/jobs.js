// The screen with everyone's own jobs, whichever page started them, and their schedules.
const JobList = {
	HEADING: "jobs.heading",

	// How often jobs that are not done are looked at again, in milliseconds.
	LOOK_EVERY: 3000,

	// One's own accounts, and the one that is shown, if not all are.
	accounts: [],
	only: "",

	async show() {
		this.accounts = ( await Transport.send( "accounts.list" ) ).items;
		if ( !this.accounts.some( ( { id } ) => id === this.only ) ) this.only = "";
		const list = Build.make( "div" , "shell-rows" );
		const older = Build.button( Text.get( "logs.older" ) , async () => {
			const { items , next } = await Transport.send( "jobs.list" , { ...this.wanted() , cursor: older.dataset.next } );
			list.append( ...items.map( ( job ) => this.row( job ) ) );
			this.offer( older , next );
		});
		const [ { items , next } , schedules , always ] = await Promise.all( [ Transport.send( "jobs.list" , this.wanted() ) , Schedules.card( this.accounts ) , AlwaysOn.cards( this.accounts ) ] );
		this.fill( list , items );
		this.offer( older , next );
		this.watch( list , items );
		const choice = Build.select( [ [ "" , Text.get( "switch.all" ) ] , ...this.accounts.map( ( account ) => [ account.id , Switch.nameOf( account ) ] ) ] , this.only );
		choice.addEventListener( "change" , () => {
			this.only = choice.value;
			Shell.open();
		});
		return [ this.accounts.length > 1 && Build.card( "" , Build.field( Text.get( "switch.heading" ) , choice ) ) , schedules , ...always , Build.card( Text.get( "jobs.all" ) , list , Build.buttons( older ) ) ];
	},

	wanted() {
		return this.only ? { account: this.only } : {};
	},

	placeOf( { account , instance } ) {
		const own = this.accounts.find( ( { id } ) => id === account );
		return this.accounts.length > 1 && own ? Switch.nameOf( own ) : instance.name;
	},

	offer( older , next ) {
		older.dataset.next = next;
		older.hidden = next === "";
	},

	fill( list , jobs ) {
		list.replaceChildren( ...jobs.length > 0 ? jobs.map( ( job ) => this.row( job ) ) : [ Build.empty( Text.get( "jobs.empty" ) ) ] );
	},

	isGoing( { state } ) {
		return state === "waiting" || state === "running";
	},

	// watch draws the rows of jobs again that go on, and leaves the others.
	async watch( list , jobs ) {
		const turn = Shell.turn;
		let shown = jobs;
		while ( shown.some( this.isGoing ) ) {
			await new Promise( ( resolve ) => { setTimeout( resolve , this.LOOK_EVERY ); } );
			if ( turn !== Shell.turn ) return;
			const { items } = await Transport.send( "jobs.list" , this.wanted() ).catch( () => ( { items: shown } ) );
			for ( const job of items ) {
				const before = shown.find( ( { id } ) => id === job.id );
				const row = [ ...list.children ].find( ( { dataset } ) => dataset.id === job.id );
				if ( before && row && JSON.stringify( before ) !== JSON.stringify( job ) ) row.replaceWith( this.row( job ) );
			}
			shown = shown.map( ( job ) => items.find( ( { id } ) => id === job.id ) ?? job );
		}
	},

	state( { state } ) {
		return Text.get( { waiting: "jobs.waiting" , running: "jobs.running" , finished: "jobs.finished" , failed: "jobs.failed" , cancelled: "jobs.cancelled" }[ state ] );
	},

	row( job ) {
		const { done , text } = job.progress ?? {};
		const isGoing = this.isGoing( job );
		const progress = typeof done === "number" && isGoing && `${new Intl.NumberFormat( [] , { style: "percent" } ).format( done )} ${text ?? ""}`;
		const small = "btn-outline-secondary btn-sm";
		const row = Build.row( {
			icon: "gear",
			name: job.lambda,
			details: [ `${this.state( job )} · ${Build.time( job.created_at )}` , progress , `${job.page} · ${this.placeOf( job )}` ],
			buttons: [
				Build.button( Text.get( "jobs.log_button" ) , () => this.log( job ) , small ),
				!isGoing && Build.button( Text.get( "jobs.result_button" ) , () => this.result( job ) , small ),
				isGoing && Build.button( Text.get( "jobs.cancel_button" ) , () => Transport.send( "jobs.cancel" , { id: job.id } ) , small ),
			],
		});
		row.dataset.id = job.id;
		return row;
	},

	log( { id , lambda } ) {
		return Manage.enter( async () => {
			const { lines } = await Transport.send( "jobs.log" , { id } );
			const text = lines.map( ( { time , level , text } ) => `${new Date( time ).toLocaleTimeString()} ${level} ${text}` ).join( "\n" );
			return [ lambda , Build.card( Text.get( "jobs.log_button" ) , Build.code( text || Text.get( "logs.none" ) ) ) ];
		});
	},

	// result shows what came out. A private one is opened here, and the host cannot read it.
	result( { id , lambda , account } ) {
		return Manage.enter( async () => {
			const found = await Transport.send( "jobs.result" , { id } );
			const outcome = found.sealed === undefined ? { result: found.value } : await Jobs.outcomeOf( account , id , found );
			const text = outcome.error ? outcome.error.message : JSON.stringify( outcome.result , null , 2 );
			return [ lambda , Build.card( Text.get( "jobs.result_button" ) , Build.code( text ?? "" ) ) ];
		});
	},
};
