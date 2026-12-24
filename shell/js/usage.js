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

	async show() {
		const [ { commit , disk , memory , running , jobs_running , jobs_waiting } , { is_replaced } ] = await Promise.all( [ Transport.send( "host.usage" ) , Transport.send( "repos.all" ) ] );
		const parts = disk.parts.filter( ( { bytes } ) => bytes > 0 ).sort( ( one , other ) => other.bytes - one.bytes );
		const largest = parts[ 0 ]?.bytes ?? 1;
		const collections = disk.collections.filter( ( { bytes , file_bytes } ) => bytes + file_bytes > 0 );
		return [
			is_replaced && Build.make( "p" , "alert alert-warning" , Text.get( "attention.config" ) ),
			disk.stage !== "good" && Build.make( "p" , "alert alert-warning" , Text.get( "attention.disk" ) ),
			Build.card( Text.get( "usage.disk" ),
				Build.line( Text.get( "usage.left" , { left: Build.bytes( disk.left ) , most: Build.bytes( disk.most ) } ) , "mb-3" ),
				...parts.map( ( part ) => this.part( Text.get( this.KINDS[ part.kind ] , { name: part.name ?? "" } ) , part.bytes , largest ) ),
				collections.length > 0 && Build.more( Text.get( "usage.collections" ) , ...collections.map( ( one ) => Build.line( Text.get( "usage.collection" , {
					name: one.name , instance: one.instance , bytes: Build.bytes( one.bytes ) , file_bytes: Build.bytes( one.file_bytes ),
				} ) ) ) ),
			),
			Build.card( Text.get( "usage.memory" ) , Build.line( Text.get( "usage.memory_used" , { used: Build.bytes( memory.used ) , most: Build.bytes( memory.most ) , idle: memory.idle } ) , "" ) ),
			Build.card( Text.get( "usage.running" ),
				Build.rows( running.map( ( { name , since } ) => Build.row( { icon: "lightning" , name: name ?? "" , details: [ Text.get( "usage.since" , { time: Build.time( since ) } ) ] } ) ) , Text.get( "usage.nothing_runs" ) ),
				Build.line( Text.get( "usage.jobs" , { running: jobs_running , waiting: jobs_waiting } ) , "small text-body-secondary mt-2" ),
			),
			Build.card( Text.get( "usage.settings" ) , Build.line( Text.get( "usage.settings_help" ) , "" ) , commit && Build.line( Text.get( "usage.commit" , { commit } ) , "small text-body-secondary mt-2" ) ),
		];
	},

	part( name , bytes , largest ) {
		const bar = Build.make( "progress" , "shell-part" );
		Object.assign( bar , { max: largest , value: bytes } );
		bar.setAttribute( "aria-label" , name );
		return Build.make( "div" , "mb-2" , Build.make( "p" , "mb-0 shell-between" , Build.make( "span" , "" , name ) , Build.make( "span" , "" , Build.bytes( bytes ) ) ) , bar );
	},
};
