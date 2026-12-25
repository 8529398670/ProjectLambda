// The Host screen: what takes up the disk and the memory, and what runs now.
const Usage = {
	HEADING: "usage.heading",

	KINDS: {
		instance: "usage.instance",
		tests: "usage.tests",
		logs: "usage.logs",
		repos: "usage.repos",
		versions: "usage.versions",
		images: "usage.images",
		rest: "usage.rest",
	},

	// What is less safe without virtual machines.
	WEAKER: [ "kernel" , "hosts" , "scratch" , "memory" ],

	// What a packed app adds to the end of the screen. Each gives a card.
	more: [],

	async show() {
		const [ { commit , disk , memory , running , jobs_running , jobs_waiting , has_machines } , { is_replaced } , alerts ] = await Promise.all( [ Transport.send( "host.usage" ) , Transport.send( "repos.all" ) , Transport.send( "alerts.show" ) ] );
		const parts = disk.parts.filter( ( { bytes } ) => bytes > 0 ).sort( ( one , other ) => other.bytes - one.bytes );
		const largest = parts[ 0 ]?.bytes ?? 1;
		const collections = disk.collections.filter( ( { bytes , file_bytes } ) => bytes + file_bytes > 0 );
		const sum = ( name ) => disk.collections.reduce( ( all , one ) => all + one[ name ] , 0 );
		return [
			is_replaced && Build.make( "p" , "alert alert-warning" , Text.get( "attention.config" ) ),
			Shell.onlyApp && !has_machines && Build.card( Text.get( "usage.processes" ) , Build.line( Text.get( "usage.processes_help" ) , "" ),
				Build.make( "ul" , "mb-0 mt-2" , ...this.WEAKER.map( ( name ) => Build.make( "li" , "" , Text.get( `usage.weaker_${name}` ) ) ) ) ),
			disk.stage !== "good" && Build.make( "p" , "alert alert-warning" , Text.get( "attention.disk" ) ),
			Build.card( Text.get( "usage.disk" ),
				Build.line( Text.get( "usage.left" , { left: Build.bytes( disk.left ) , most: Build.bytes( disk.most ) } ) , "mb-3" ),
				...parts.map( ( part ) => this.part( Text.get( this.KINDS[ part.kind ] , { name: part.name ?? "" } ) , part.bytes , largest ) ),
				collections.length > 0 && Build.more( Text.get( "usage.collections" ) , ...collections.map( ( one ) => Build.line( Text.get( "usage.collection" , {
					name: one.name , instance: one.instance , bytes: Build.bytes( one.bytes ) , file_bytes: Build.bytes( one.file_bytes ),
				} ) ) ) ),
			),
			Build.card( Text.get( "usage.old" ),
				Build.line( Text.get( "usage.trash" , { bytes: Build.bytes( sum( "trash_bytes" ) ) } ) , "" ),
				Build.line( Text.get( "usage.copies" , { bytes: Build.bytes( sum( "copy_bytes" ) ) } ) , "mb-3" ),
				...this.shorten(),
			),
			Build.card( Text.get( "usage.memory" ) , Build.line( Text.get( "usage.memory_used" , { used: Build.bytes( memory.used ) , most: Build.bytes( memory.most ) , idle: memory.idle } ) , "" ) ),
			Build.card( Text.get( "usage.running" ),
				Build.rows( running.map( ( { name , since } ) => Build.row( { icon: "lightning" , name: name ?? "" , details: [ Text.get( "usage.since" , { time: Build.time( since ) } ) ] } ) ) , Text.get( "usage.nothing_runs" ) ),
				Build.line( Text.get( "usage.jobs" , { running: jobs_running , waiting: jobs_waiting } ) , "small text-body-secondary mt-2" ),
			),
			this.alerts( alerts ),
			Build.card( Text.get( "usage.settings" ) , Build.line( Text.get( Shell.onlyApp ? "usage.only_app_help" : "usage.settings_help" ) , "" ) , commit && Build.line( Text.get( "usage.commit" , { commit } ) , "small text-body-secondary mt-2" ) ),
			...await Promise.all( this.more.map( ( card ) => card() ) ),
		];
	},

	// alerts says who is told when something needs the owner, and who looks if the host is up.
	alerts( { senders , watched_by } ) {
		const names = { pushover: "Pushover" , ipb: "iPB" };
		const place = Build.make( "div" , "" );
		const list = ( senders ) => place.replaceChildren( Build.rows( senders.map( ( { kind , problem } ) => Build.row( { icon: "bell" , name: names[ kind ] ?? kind , problem: Build.sentence( problem ) } ) ) , Text.get( "usage.no_senders" ) ) );
		list( senders );
		const test = Build.button( Text.get( "usage.test_alert" ) , async () => {
			const tried = ( await Transport.send( "alerts.test" ) ).senders;
			list( tried );
			if ( tried.every( ( { problem } ) => !problem ) ) Manage.tell( Text.get( "usage.tested_alert" ) );
		} );
		return Build.card( Text.get( "usage.alerts" ) , place , senders.length > 0 && Build.buttons( test ),
			!Shell.onlyApp && Build.line( watched_by ? Text.get( "usage.watched_by" , { name: watched_by } ) : Text.get( "usage.not_watched" ) , "mt-3" ) );
	},

	// shorten deletes what is old before its time.
	shorten() {
		const day = 24 * 60 * 60;
		const age = Build.select( [ [ "0" , Text.get( "usage.any_age" ) ] , ...[ 7 , 30 , 90 ].map( ( days ) => [ String( days * day ) , Text.get( "usage.older" , { days } ) ] ) ] , "0" );
		const button = ( text , what ) => Devices.button( text , async () => {
			await Transport.send( "trash.shorten" , { ...what , older_than: Number( age.value ) } );
			Manage.said = Text.get( "usage.shortened" );
			await Shell.open();
		} );
		return [ Build.field( Text.get( "usage.age" ) , age , Text.get( "usage.age_help" ) ) , Build.buttons( button( "usage.empty_trash" , { trash: true } ) , button( "usage.delete_copies" , { copies: true } ) ) ];
	},

	part( name , bytes , largest ) {
		const bar = Build.make( "progress" , "shell-part" );
		Object.assign( bar , { max: largest , value: bytes } );
		bar.setAttribute( "aria-label" , name );
		return Build.make( "div" , "mb-2" , Build.make( "p" , "mb-0 shell-between" , Build.make( "span" , "" , name ) , Build.make( "span" , "" , Build.bytes( bytes ) ) ) , bar );
	},
};
