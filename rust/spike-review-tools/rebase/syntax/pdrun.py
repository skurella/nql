import sys
sys.path.insert(0, "/home/user/nql/python/tools")
import parse_diff as pd
pd.check_binary=lambda: None
sys.argv=["parse_diff"]+sys.argv[1:]
pd.main()
