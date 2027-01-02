//! The filter on system calls. If WebAssembly itself were broken, this and the wall of the runner
//! are what keeps the lambda in.

/// Lets this process do nothing from now on but talk over its sockets, use memory and wait. It
/// makes no thread and no process, opens no file, and turns no memory into code.
#[ cfg( target_os = "linux" ) ]
pub fn close() -> anyhow::Result<()> {
	use std::collections::BTreeMap;

	use libc as c;
	use seccompiler::{
		SeccompAction , SeccompCmpArgLen , SeccompCmpOp , SeccompCondition , SeccompFilter ,
		SeccompRule , apply_filter_all_threads ,
	};

	let mut rules: BTreeMap<i64 , Vec<SeccompRule>> = [
		c::SYS_read ,
		c::SYS_write ,
		c::SYS_readv ,
		c::SYS_writev ,
		c::SYS_recvfrom ,
		c::SYS_sendto ,
		c::SYS_recvmsg ,
		c::SYS_sendmsg ,
		c::SYS_shutdown ,
		c::SYS_connect ,
		c::SYS_close ,
		c::SYS_getsockopt ,
		c::SYS_setsockopt ,
		c::SYS_getsockname ,
		c::SYS_getpeername ,
		c::SYS_epoll_ctl ,
		c::SYS_epoll_pwait ,
		c::SYS_ppoll ,
		c::SYS_futex ,
		c::SYS_munmap ,
		c::SYS_madvise ,
		c::SYS_mremap ,
		c::SYS_brk ,
		c::SYS_clock_gettime ,
		c::SYS_clock_nanosleep ,
		c::SYS_nanosleep ,
		c::SYS_sched_yield ,
		c::SYS_getrandom ,
		c::SYS_gettid ,
		c::SYS_getpid ,
		c::SYS_sigaltstack ,
		c::SYS_rt_sigprocmask ,
		c::SYS_rt_sigreturn ,
		c::SYS_rt_sigaction ,
		c::SYS_restart_syscall ,
		c::SYS_exit ,
		c::SYS_exit_group ,
		#[ cfg( target_arch = "x86_64" ) ]
		c::SYS_epoll_wait ,
		#[ cfg( target_arch = "x86_64" ) ]
		c::SYS_poll ,
	]
	.into_iter()
	.map( |call| ( call , Vec::new() ) )
	.collect();
	let only = |at: u8 , how: SeccompCmpOp , value: u64| -> anyhow::Result<Vec<SeccompRule>> {
		let condition = SeccompCondition::new( at , SeccompCmpArgLen::Dword , how , value )?;
		Ok( vec![ SeccompRule::new( vec![ condition ] )? ] )
	};
	// Memory for data, and never for code.
	let code = c::PROT_EXEC as u64;
	for call in [ c::SYS_mmap , c::SYS_mprotect ] {
		rules.insert( call , only( 2 , SeccompCmpOp::MaskedEq( code ) , 0 )? );
	}
	rules.insert( c::SYS_socket , only( 0 , SeccompCmpOp::Eq , c::AF_UNIX as u64 )? );
	let mut flags = Vec::new();
	for what in [ c::F_GETFL , c::F_SETFL , c::F_GETFD , c::F_SETFD ] {
		flags.extend( only( 1 , SeccompCmpOp::Eq , what as u64 )? );
	}
	rules.insert( c::SYS_fcntl , flags );
	rules.insert( c::SYS_ioctl , only( 1 , SeccompCmpOp::Eq , c::FIONBIO as u64 )? );

	let filter = SeccompFilter::new(
		rules ,
		// A program that is asked for its size or a file should go on with an error.
		SeccompAction::Errno( c::EPERM as u32 ) ,
		SeccompAction::Allow ,
		std::env::consts::ARCH.try_into()? ,
	)?;
	let filter: seccompiler::BpfProgram = filter.try_into()?;
	apply_filter_all_threads( &filter )?;
	Ok( () )
}

/// Only Linux has it.
#[ cfg( not( target_os = "linux" ) ) ]
pub fn close() -> anyhow::Result<()> {
	Ok( () )
}
