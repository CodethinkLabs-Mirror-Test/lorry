
//TODO in tests where we assert errors, rewrite to assert the specific error case we are expecting

//TODO test cases to create:
/*

TODO Should we fail during a mirror to git-a, git-b should stay intact. When we contonually mirror again and again, git-b will continue to stay intact, and it is git-a that is always deleted

    //test a/b switching in a context where things fail; i.e the backups should be OK
    //the case in which the a/b switching is suspposed gto protect us is when the process is killed partway through the mirroring process, or the system crashes or something
    //TODO how could I induce such a failure? Is the upstream dissapearign enough?
        //looking at the old tests - yes!


//TODO test the check_ssl_certificates option

//TODO test supplying SSL certs with the lorry

//TODO test supplying refspec option with the lorry
//Do these need testing? On some level that's just testing if `git` works
*/
