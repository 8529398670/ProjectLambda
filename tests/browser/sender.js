// Runs docker/backup.sh for a host of the tests.
import { execFile } from "node:child_process";
import { chmod , mkdir , writeFile } from "node:fs/promises";
import path from "node:path";
import { promisify } from "node:util";

export const run = promisify( execFile );
export const root = path.join( import.meta.dirname , "../.." );

// sender gives what runs docker/backup.sh for a host. `breaks` is a line of shell that runs
// before the real rclone, and can end it.
export async function sender( host ) {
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
