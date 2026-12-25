// Backups with the real docker/backup.sh and the real rclone, and a folder for the place where
// they go. Only Docker is not real.
import { execFile } from "node:child_process";
import { chmod , mkdir , readdir , readFile , rm , writeFile } from "node:fs/promises";
import path from "node:path";
import { promisify } from "node:util";
import { confirmKeys , expect , startSetup , test } from "./fixtures.js";

const run = promisify( execFile );
const root = path.join( import.meta.dirname , "../.." );

// sender gives what runs docker/backup.sh for a host. `breaks` is a line of shell that runs
// before the real rclone, and can end it.
async function sender( host ) {
	const bin = path.join( host.folder , "bin" );
	await mkdir( bin , { recursive: true } );
	const real = ( await run( "which" , [ "rclone" ] ) ).stdout.trim();
	const put = async ( name , text ) => {
		await writeFile( path.join( bin , name ) , `#!/bin/bash\n${text}\n` );
		await chmod( path.join( bin , name ) , 0o755 );
	};
	await put( "docker" , [
		`if [ "$1" = container ]; then echo true; exit; fi`,
		`shift 4; cd "${host.folder}" && exec "${root}/target/debug/host" "$@"`,
	].join( "\n" ) );
	return async ( breaks = "" ) => {
		await put( "rclone" , `${breaks}\nexec "${real}" "$@"` );
		const env = { PATH: `${bin}:${process.env.PATH}` , HOME: host.folder , RCLONE_CONFIG: "/dev/null" };
		return run( path.join( root , "docker/backup.sh" ) , [] , { env } );
	};
}

const drive = async ( host ) => ( await readdir( path.join( host.folder , "drive" ) , { recursive: true , withFileTypes: true } ) )
	.filter( ( entry ) => entry.isFile() ).map( ( entry ) => path.join( path.basename( entry.parentPath ) , entry.name ) ).sort();
const nights = async ( host ) => ( await drive( host ) ).filter( ( name ) => name.startsWith( "nightly/" ) );

test( "the script sends what the host wants" , async ( { owner , host } ) => {
	// Every step starts several programs.
	test.slow();
	const send = await sender( host );
	await mkdir( path.join( host.folder , "drive" ) );
	const rows = owner.locator( "#manage-body .shell-row" );
	await owner.goto( "/_host/backups" );
	await expect( owner.locator( "#manage-body" ) ).toContainText( "There are none yet" );

	// Each of these breaks off, says why, and leaves nothing that the next run cannot put right.
	for ( const [ breaks , reason ] of [
		[ `[ "$1" != rcat ] || { cat >/dev/null; echo "ERROR : no space left" >&2; exit 1; }` , "no space left" ],
		[ `[ "$1" != rcat ] || { head -c 100 | "${( await run( "which" , [ "rclone" ] ) ).stdout.trim()}" rcat "\${@: -1}"; exit 0; }` , "is not there as it should be" ],
		[ `[ "$1" != lsjson ] || { echo "ERROR : sign in again" >&2; exit 1; }` , "sign in again" ],
	] ) {
		await expect( send( breaks ) ).rejects.toThrow();
		await owner.reload();
		await expect( owner.locator( "#manage-body .alert-warning" ) ).toContainText( reason );
		expect( await nights( host ) ).toEqual( [] );
	}

	await send();
	const files = await drive( host );
	expect( files.filter( ( name ) => name.startsWith( "nightly/" ) ) ).toHaveLength( 1 );
	expect( files.some( ( name ) => name.startsWith( "versions/" ) ) ).toBe( true );
	await owner.reload();
	await expect( rows ).toHaveCount( 1 );
	await expect( owner.locator( "#manage-body .alert-warning" ) ).toHaveCount( 0 );
	expect( await host.command( "backups" ) ).toMatch( /^\S+ {2}\d+ files, \d+ MB\n\d+ MB in / );

	// Nothing more is to do, until the owner wants another one. A lost file comes again with it.
	await send();
	expect( await drive( host ) ).toEqual( files );
	const lost = files.find( ( name ) => name.startsWith( "versions/" ) );
	await rm( path.join( host.folder , "drive" , lost ) );
	await host.halt();
	await host.relaunch();
	await owner.reload();
	await owner.getByRole( "button" , { name: "Back up now" } ).click();
	await expect( owner.locator( "#manage-said" ) ).toContainText( "within a few minutes" );
	await send();
	expect( await drive( host ) ).toContain( lost );
	expect( await nights( host ) ).toHaveLength( 1 );
	await owner.reload();
	await expect( rows ).toHaveCount( 1 );
	await expect( owner.locator( "#manage-body" ) ).toContainText( "The machine asked last" );

	// The keys are nowhere in the folder of the host.
	const secrets = [ ...host.keys.matchAll( /^(?:backup|report): (\S+)$/gm ) ].map( ( [ , key ] ) => key );
	expect( secrets ).toHaveLength( 2 );
	const all = await readdir( host.folder , { recursive: true , withFileTypes: true } );
	for ( const entry of all.filter( ( entry ) => entry.isFile() ) ) {
		const bytes = await readFile( path.join( entry.parentPath , entry.name ) );
		for ( const secret of secrets ) expect( bytes.includes( secret ) || bytes.includes( Buffer.from( secret , "hex" ) ) , entry.name ).toBe( false );
	}
} );

test( "setup ends once the keys are saved" , async ( { page , fresh } ) => {
	await startSetup( page , fresh );
	await page.locator( "#recovery-saved" ).click();
	await page.locator( "#passkey-later" ).click();
	const [ code , button ] = [ page.locator( "#keys-code input" ) , page.locator( "#keys-code button" ) ];
	await code.fill( "ABCD2345" );
	await button.click();
	await expect( page.locator( "#problem" ) ).toContainText( "not the code" );
	// No other address leads past it.
	await page.goto( `${fresh.address}/_host/apps` );
	await code.waitFor();
	await expect( page.locator( "#bar" ) ).toBeHidden();
	// Only the keys that were made last count.
	const old = await fresh.saveKeys();
	await fresh.saveKeys();
	await code.fill( old );
	await button.click();
	await expect( page.locator( "#problem" ) ).toContainText( "not the code" );
	await confirmKeys( page , fresh );
	await page.locator( "#home-empty" ).waitFor();

	// New ones can come at any time, on the screen for backups.
	const next = await fresh.saveKeys();
	await page.goto( `${fresh.address}/_host/backups` );
	await page.locator( "#manage-body form input" ).fill( next.toLowerCase() );
	await page.locator( "#manage-body form button" ).click();
	await expect( page.locator( "#manage-said" ) ).toContainText( "count now" );
	await expect( page.locator( "#manage-body form" ) ).toHaveCount( 0 );
} );
