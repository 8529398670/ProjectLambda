/** Uses a verb, and gives its result or its error as the host sent them. */
export const envelopeOf = async ( verb , input ) => {
	try {
		return { status: 200 , result: await host.call( verb , input ) };
	} catch ( failure ) {
		if ( !( failure instanceof host.Error ) ) throw failure;
		const { name: _ , status , ...error } = failure;
		return { status , error: { message: failure.message , ...error } };
	}
};
